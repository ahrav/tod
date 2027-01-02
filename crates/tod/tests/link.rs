#![cfg(target_os = "linux")]

#[path = "link/agent.rs"]
mod agent;
#[path = "link/live.rs"]
mod live;
#[path = "link/placed.rs"]
mod placed_program;
#[path = "service/support.rs"]
mod support;
#[path = "link/terminal_order.rs"]
mod terminal_order;
#[path = "link/withheld.rs"]
mod withheld;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::num::NonZeroU32;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use agent::Act;
use support::{Case, Child, DEADLINE};
use tod::link::{
    BODY_MAX, DOCUMENT_MAX, FrameFault, LinkFrame, ProgramEnd, TurnEnd, http, read_link,
    run::result, write_answer, write_call,
};

const VARIABLE: &str = "TOD_SESSION_TEST_NO_UNIT";
const CANARY: &str = "TOD_LINK_CANARY";
const DOCUMENT: &str = r#"{"act":"quiet"}"#;
const RESULT_FLAGS_KNOWN: bool = cfg!(any(
    target_arch = "aarch64",
    target_arch = "arm",
    target_arch = "riscv64",
    target_arch = "x86",
    target_arch = "x86_64"
));
const PROMPT: &str = "Read the bundle and say what failed.";
const REFUSED: &str = r#"{"type":"error","error":{"type":"invalid_request_error","message":"The request is refused."}}"#;
const TOO_LARGE: &str = r#"{"type":"error","error":{"type":"request_too_large","message":"The request is too large."}}"#;

const _: () = assert!(agent::HANG.as_secs() >= 8 * DEADLINE.as_secs());

fn expected_end(end: TurnEnd, document: &str) -> LinkFrame {
    let document = if RESULT_FLAGS_KNOWN { document } else { "" };
    LinkFrame::End(end, document.into())
}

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
    ended: Receiver<()>,
}

impl Listening {
    fn new() -> Self {
        Self::limited(None)
    }

    fn limited(limit: Option<NonZeroU32>) -> Self {
        let (listener, port) = http::link_listener(None).expect("the listener binds");
        let (input, answers) = io::pipe().expect("a pipe");
        let (frames, output) = io::pipe().expect("a pipe");
        let (sender, ended) = mpsc::channel();
        let outside = move || {
            let _ = sender.send(());
        };
        thread::spawn(move || {
            let output = Mutex::new(output);
            if limit.is_none() {
                return http::serve(&listener, input, &output, outside);
            }
            let accept = || listener.accept().map(|(stream, _)| stream);
            http::serve_within(limit, accept, input, &output, outside)
        });
        Self {
            port,
            answers,
            frames,
            ended,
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
        assert_answer(&stream, "200 OK", answer);
    }
}

fn post(length: usize) -> String {
    format!("POST /messages HTTP/1.1\r\nx-api-key: a-key\r\ncontent-length: {length}\r\n\r\n")
}

fn assert_answer(mut stream: &TcpStream, status: &str, body: &[u8]) {
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).expect("the answer");
    let length = body.len();
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n"
    );
    let (found, rest) = answer.split_at(head.len().min(answer.len()));
    assert_eq!(String::from_utf8_lossy(found), head);
    assert!(rest == body, "the answer's body");
}

#[test]
fn a_post_becomes_one_call_frame_and_its_answer_frame_a_200() {
    within(|| {
        let mut listening = Listening::new();
        listening.served(&[b'b'; 100], &[b'a'; 32]);
        listening.served(b"an empty answer", b"");
        listening.served(b"the longest answer", &vec![b'a'; BODY_MAX]);
    });
}

#[test]
fn every_other_request_reads_400_with_no_frame_and_the_listener_goes_on() {
    within(|| {
        let mut listening = Listening::new();
        let long = |line| {
            format!(
                "{line} HTTP/1.1\r\ncontent-length: {}\r\n\r\n",
                BODY_MAX + 1
            )
        };
        for request in [
            &*long("GET /messages"),
            &*long("POST /other"),
            "GET /messages HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /other HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "post /messages HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /Messages HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /messages?a=1 HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /messages/ HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /messages HTTP/1.1\r\n\r\n",
            "POST /messages HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n",
            "no head at all\r\n\r\n",
        ] {
            let stream = listening.sent(request.into());
            assert_answer(&stream, "400 Bad Request", REFUSED.as_bytes());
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
        assert_answer(&stream, "413 Content Too Large", TOO_LARGE.as_bytes());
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

fn queued_second(disconnect_first: bool) {
    within(move || {
        let mut listening = Listening::new();
        let address = ("127.0.0.1", listening.port);
        let mut first = TcpStream::connect(address).expect("the first connection");
        let peer = first.local_addr().expect("the first client's address");
        let mut second = TcpStream::connect(address).expect("the second connection");
        // The second POST is complete before the listener can frame the first.
        second
            .write_all(&[post(6).as_bytes(), b"second"].concat())
            .expect("the second POST");
        first
            .write_all(&[post(5).as_bytes(), b"first"].concat())
            .expect("the first POST");
        listening.call(b"first");
        let first = (!disconnect_first).then_some(first);

        let endpoint = |port| format!("{:08X}:{port:04X}", u32::from_ne_bytes([127, 0, 0, 1]));
        let local = endpoint(listening.port);
        let remote = endpoint(peer.port());
        loop {
            let table = fs::read_to_string("/proc/self/net/tcp").expect("the TCP table");
            let mut queue = None;
            let mut state = None;
            for row in table.lines().skip(1) {
                let fields: Vec<_> = row.split_whitespace().collect();
                match fields.as_slice() {
                    [_, addr, _, "0A", queues, ..] if *addr == local => {
                        queue = queues.split_once(':').map(|(_, rx)| rx);
                    }
                    [_, addr, peer, found, ..] if *addr == remote && *peer == local => {
                        state = Some(*found);
                    }
                    _ => (),
                }
            }
            // For a Linux LISTEN socket, rx_queue counts connections waiting for accept.
            assert_eq!(queue, Some("00000001"), "queued POST");
            // In FIN_WAIT1 or CLOSING the client's FIN still awaits acknowledgment.
            if disconnect_first && matches!(state, Some("04" | "0B")) {
                thread::yield_now();
                continue;
            }
            if disconnect_first {
                assert!(
                    matches!(state, Some("05" | "06") | None),
                    "the client's FIN is acknowledged or the socket is gone: {state:?}"
                );
            } else {
                assert_eq!(state, Some("01"));
            }
            break;
        }

        write_answer(&mut listening.answers, b"one").expect("the answer frame");
        if let Some(first) = first {
            assert_answer(&first, "200 OK", b"one");
        }
        listening.call(b"second");
        write_answer(&mut listening.answers, b"two").expect("the second answer frame");
        assert_answer(&second, "200 OK", b"two");
        listening.served(b"third", b"three");
    });
}

#[test]
fn a_second_post_stays_queued_while_the_first_client_waits_for_its_answer() {
    queued_second(false);
}

#[test]
fn a_client_that_left_loses_its_answer_and_the_next_two_each_read_their_own() {
    queued_second(true);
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
            assert_answer(&stream, "413 Content Too Large", TOO_LARGE.as_bytes());
            listening.served(b"next", b"{}");
        }
    });
}

#[test]
fn an_answer_with_no_call_outstanding_ends_the_reader_of_answers() {
    within(|| {
        for calls in 0..2 {
            let mut listening = Listening::new();
            for _ in 0..calls {
                listening.served(b"one", b"1");
            }
            write_answer(&mut listening.answers, b"{}").expect("the answer frame");
            guarded("the reader's end", &listening.ended);
        }
    });
}

struct Held(PipeWriter, Receiver<()>);

impl Write for Held {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.1.recv().map_err(|_| io::ErrorKind::BrokenPipe.into())
    }
}

struct Watched {
    answers: PipeReader,
    left: usize,
    seen: mpsc::Sender<&'static str>,
}

impl Read for Watched {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            let _ = self.seen.send("the next header");
        }
        let read = self.answers.read(bytes)?;
        self.left = self.left.saturating_sub(read);
        Ok(read)
    }
}

#[test]
fn an_answer_ahead_of_the_call_frames_flush_finds_the_call_marked() {
    within(|| {
        let (listener, port) = http::link_listener(None).expect("the listener binds");
        let (given, mut answers) = io::pipe().expect("a pipe");
        let (mut frames, output) = io::pipe().expect("a pipe");
        let (release, held) = mpsc::channel();
        let (seen, next) = mpsc::channel();
        let ended = seen.clone();
        let mut answer = Vec::new();
        write_answer(&mut answer, b"{}").expect("the answer frame");
        let input = Watched {
            answers: given,
            left: answer.len(),
            seen,
        };
        let outside = move || {
            let _ = ended.send("the end from outside");
        };
        let output = Mutex::new(Held(output, held));
        thread::spawn(move || http::serve(&listener, input, &output, outside));
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("a connection");
        let request = [post(1).as_bytes(), b"b"].concat();
        stream.write_all(&request).expect("the request");
        let frame = read_link(&mut frames);
        assert_eq!(frame, Ok(LinkFrame::Call(b"b".to_vec())));
        answers.write_all(&answer).expect("the answer frame");
        assert_eq!(guarded("the reader's next step", &next), "the next header");
        release.send(()).expect("the flush waits");
        assert_answer(&stream, "200 OK", b"{}");
    });
}

#[test]
fn two_listeners_stand_at_once_each_on_a_port_of_its_own() {
    let first = http::link_listener(None).expect("a listener");
    let second = http::link_listener(None).expect("a second listener");
    assert_ne!(first.1, second.1);
}

#[test]
fn the_links_listener_names_its_socket_type_on_four_lines() {
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/src/link/http.rs");
    let source = fs::read_to_string(source).expect("the listener's source");
    let code = source.lines().map(str::trim);
    let naming = code.filter(|line| line.contains("TcpListener") && !line.starts_with("//"));
    assert_eq!(
        naming.collect::<Vec<_>>(),
        [
            "use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};",
            "pub fn link_listener(port: Option<NonZeroU16>) -> io::Result<(TcpListener, u16)> {",
            "let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port.map_or(0, NonZeroU16::get)))?;",
            "listener: &TcpListener,",
        ]
    );
}

type Next = Result<Option<LinkFrame>, FrameFault>;

fn next(output: &mut PipeReader) -> Next {
    let mut first = [0];
    if output.read(&mut first).expect("the output reads") == 0 {
        return Ok(None);
    }
    read_link(&mut first.chain(output)).map(Some)
}

fn closed(frames: &Receiver<Next>) {
    let end = guarded("the output's end", frames);
    assert_eq!(end, Ok(None), "no byte behind the last frame");
}

fn marked(mut fifo: File) -> File {
    let mark = started(move || {
        let mut mark = [0];
        fifo.read_exact(&mut mark).map(|()| (mark, fifo))
    });
    let (mark, fifo) = guarded("the program's mark", &mark).expect("a byte");
    assert_eq!(mark, *b"x", "the program's mark");
    fifo
}

struct Launched {
    child: Child,
    input: PipeWriter,
    output: PipeReader,
    fifo: Receiver<File>,
}

struct Linked {
    case: Case,
    child: Child,
    input: PipeWriter,
    frames: Receiver<Next>,
    fifo: Receiver<File>,
}

fn fifo(case: &Case) -> PathBuf {
    case.root().join("fifo")
}

fn place(case: &Case) -> PathBuf {
    case.root().join("place")
}

fn prompt(case: &Case) -> PathBuf {
    case.root().join("session/prompt.md")
}

fn placed(case: &Case) -> Command {
    let session = case.root().join("session");
    fs::create_dir(&session).expect("the session directory");
    fs::create_dir(place(case)).expect("the working place");
    fs::write(prompt(case), PROMPT).expect("the prompt");
    mkfifo(&fifo(case));
    mkfifo(&place(case).join(agent::GATE));
    let mut link = Command::new(env!("CARGO_BIN_EXE_tod"));
    link.arg("link").args([session, place(case)]);
    link.env_remove(VARIABLE).env(CANARY, "a value of the host");
    link
}

fn word(case: &Case) -> Command {
    let mut link = placed(case);
    link.args(agent::pairs()).arg("--");
    link
}

fn session(case: &Case, acts: &[Act]) -> Command {
    let mut link = word(case);
    link.args(agent::words("agent", &fifo(case), acts));
    link
}

fn launched(case: &Case, mut link: Command) -> Launched {
    let (given, input) = io::pipe().expect("a pipe");
    let (output, taken) = io::pipe().expect("a pipe");
    link.env(VARIABLE, "1").stdin(given).stdout(taken);
    let child = Child::grouped(link, "link");
    let fifo = fifo(case);
    let fifo = started(move || File::open(fifo).expect("the FIFO opens"));
    Launched {
        child,
        input,
        output,
        fifo,
    }
}

impl Linked {
    fn new(name: &str, acts: &[Act]) -> Self {
        let case = Case::new(name);
        let link = session(&case, acts);
        Self::of(case, link)
    }

    fn of(case: Case, link: Command) -> Self {
        let Launched {
            child,
            input,
            mut output,
            fifo,
        } = launched(&case, link);
        let (sender, frames) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let frame = next(&mut output);
                let last = !matches!(frame, Ok(Some(_)));
                if sender.send(frame).is_err() || last {
                    return;
                }
            }
        });
        Self {
            case,
            child,
            input,
            frames,
            fifo,
        }
    }

    fn frame(&self) -> LinkFrame {
        let frame = guarded("a frame of the link", &self.frames);
        frame.expect("a whole frame").expect("a frame")
    }

    fn failed(&self) -> ProgramEnd {
        match self.frame() {
            LinkFrame::Failed { ended, words } => {
                assert!(!support::found(&words, &[DOCUMENT.into()]), "no document");
                ended
            }
            frame => panic!("a failed turn's frame: {frame:?}"),
        }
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
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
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
    let end = expected_end(TurnEnd::EndTurn, DOCUMENT);
    assert_eq!(linked.frame(), end);
    closed(&linked.frames);
    Linked::gone(fifo);
    let ran = linked.child.ended();
    assert_eq!(ran.status.code(), Some(0));
    linked.case.finish();
}

fn judge(linked: &Linked, held: &[u32]) {
    let place = place(&linked.case);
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
    agent::judge_descriptors(&report, held, &fifo(&linked.case));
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
        assert!(
            result(&place) == RESULT_FLAGS_KNOWN.then_some(document),
            "the bound"
        );
        let (place, file) = row("over");
        fs::write(file, vec![b'd'; DOCUMENT_MAX + 1]).expect("a file past the bound");
        assert_eq!(result(&place), None, "one byte over");
        let (place, file) = row("empty");
        fs::write(file, b"").expect("an empty file");
        assert_eq!(result(&place), None, "an empty file");
        let (place, _) = row("absent");
        assert_eq!(result(&place), None, "no file");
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
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_failed_turn_ends_the_program_and_hands_no_document() {
    let acts = [
        Act::Result(DOCUMENT.to_owned()),
        Act::Say("a line of plain text".to_owned()),
        Act::Hang,
    ];
    let linked = Linked::new("link-failed", &acts);
    let fifo = guarded("the program's start", &linked.fifo);
    assert_eq!(linked.failed(), ProgramEnd::Killed);
    closed(&linked.frames);
    Linked::gone(fifo);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    assert_document(&linked.case);
    linked.case.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn each_stop_reason_hands_the_document_or_none_where_no_file_stands() {
    for (reason, end, document) in [
        ("max_tokens", TurnEnd::MaxTokens, DOCUMENT),
        ("max_turn_requests", TurnEnd::MaxTurnRequests, DOCUMENT),
        ("refusal", TurnEnd::Refusal, DOCUMENT),
        ("cancelled", TurnEnd::Cancelled, DOCUMENT),
        ("end_turn", TurnEnd::EndTurn, ""),
    ] {
        let mut acts = vec![Act::End(reason.to_owned())];
        if !document.is_empty() {
            acts.insert(0, Act::Result(document.to_owned()));
        }
        let linked = Linked::new("link-reason", &acts);
        let fifo = guarded("the program's start", &linked.fifo);
        let end = expected_end(end, document);
        assert_eq!(linked.frame(), end, "{reason}");
        closed(&linked.frames);
        Linked::gone(fifo);
        assert_eq!(linked.child.ended().status.code(), Some(0), "{reason}");
        linked.case.finish();
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_pairs_name_and_the_programs_path_keep_a_literal_port() {
    let case = Case::new("link-literal-port");
    let dir = case.root().join("{port}");
    fs::create_dir(&dir).expect("the program's directory");
    let program = dir.join("cp");
    std::os::unix::fs::symlink("/bin/cp", &program).expect("a symbolic link");
    let mut link = placed(&case);
    link.args(["N{port}=v{port}", "--"]).arg(program);
    link.args(["/proc/self/environ", "environ"]);
    let linked = Linked::of(case, link);
    // `cp` closes its output ahead of its exit, so the link can find it running.
    let ended = linked.failed();
    assert!(
        matches!(ended, ProgramEnd::Exit(0) | ProgramEnd::Killed),
        "{ended:?}"
    );
    closed(&linked.frames);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    let environ = fs::read_to_string(place(&linked.case).join("environ"));
    let environ = environ.expect("the program's environment");
    let port = environ.strip_prefix("N{port}=v");
    let port = port.and_then(|port| port.strip_suffix('\0'));
    let port = port.and_then(|port| port.parse::<u16>().ok());
    assert!(port.is_some_and(|port| port > 0), "{environ:?}");
    linked.case.finish();
}

fn assert_document(case: &Case) {
    let document = fs::read_to_string(place(case).join("result.json"));
    assert_eq!(document.expect("the program's document"), DOCUMENT);
}

fn released(case: &Case) {
    opened(place(case).join(agent::GATE));
}

fn opened(gate: PathBuf) {
    let opened = started(move || File::options().write(true).open(gate));
    drop(guarded("the program at its gate", &opened).expect("the gate opens"));
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_stop_reason_ends_the_session_while_a_connection_is_held_open() {
    for (name, act) in [
        ("link-held-body", Act::Withhold),
        ("link-held-call", Act::Ask(3)),
    ] {
        let asks = matches!(act, Act::Ask(_));
        let result = Act::Result(DOCUMENT.to_owned());
        let acts = [act, Act::Wait, result, Act::End("end_turn".to_owned())];
        let linked = Linked::new(name, &acts);
        let mut fifo = guarded("the program's start", &linked.fifo);
        if asks {
            assert_eq!(linked.frame(), LinkFrame::Call(b"bbb".to_vec()), "{name}");
        } else {
            fifo = marked(fifo);
        }
        released(&linked.case);
        let end = expected_end(TurnEnd::EndTurn, DOCUMENT);
        assert_eq!(linked.frame(), end, "{name}");
        closed(&linked.frames);
        Linked::gone(fifo);
        assert_eq!(linked.child.ended().status.code(), Some(0), "{name}");
        linked.case.finish();
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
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
            fifo = marked(fifo);
        }
        drop(linked.input);
        closed(&linked.frames);
        Linked::gone(fifo);
        assert_eq!(linked.child.ended().status.code(), Some(1), "{name}");
        linked.case.finish();
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_frame_of_another_kind_ends_the_link_from_outside_while_a_call_waits() {
    let mut linked = Linked::new("link-outside-kind", &[Act::Ask(1), Act::Hang]);
    let fifo = guarded("the program's start", &linked.fifo);
    assert_eq!(linked.frame(), LinkFrame::Call(b"b".to_vec()));
    let mut frame = Vec::new();
    write_call(&mut frame, b"x").expect("a frame of another kind");
    linked
        .input
        .write_all(&frame)
        .expect("the frame in one write");
    closed(&linked.frames);
    Linked::gone(fifo);
    assert_eq!(linked.child.ended().status.code(), Some(1));
    linked.case.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_inputs_end_ends_the_link_while_its_killed_program_is_held_by_a_tracer() {
    let case = Case::new("link-outside-traced");
    let acts = [Act::Traced, Act::Wait, Act::End("end_turn".to_owned())];
    let link = session(&case, &acts);
    let traced = place(&case).join(agent::TRACED);
    mkfifo(&traced);
    let linked = Linked::of(case, link);
    let fifo = marked(guarded("the program's start", &linked.fifo));
    released(&linked.case);
    Linked::gone(fifo);
    drop(linked.input);
    closed(&linked.frames);
    assert_eq!(linked.child.ended().status.code(), Some(1));
    opened(traced);
    linked.case.finish();
}

fn begun(mut output: PipeReader) -> (u8, usize, PipeReader) {
    let header = started(move || {
        let mut header = [0; 5];
        output.read_exact(&mut header).map(|()| (header, output))
    });
    let header = guarded("a frame's header", &header);
    let ([kind, length @ ..], output) = header.expect("five bytes");
    let length = usize::try_from(u32::from_le_bytes(length));
    (kind, length.expect("a length"), output)
}

fn rest(mut output: PipeReader) -> usize {
    let rest = started(move || output.read_to_end(&mut Vec::new()));
    guarded("the output's rest", &rest).expect("the output reads")
}

fn one_page(output: &PipeReader) -> usize {
    unsafe extern "C" {
        fn fcntl(descriptor: i32, command: i32, ...) -> i32;
    }
    const SET_PIPE_SIZE: i32 = 1031;
    // SAFETY: `F_SETPIPE_SZ` takes an integer, and `output` keeps the descriptor open for the call.
    let size = unsafe { fcntl(output.as_raw_fd(), SET_PIPE_SIZE, 4096) };
    usize::try_from(size).expect("the pipe takes a size")
}

fn wait_for_queued_bytes(output: &PipeReader, needed: usize) {
    unsafe extern "C" {
        safe fn tee(input: i32, output: i32, len: usize, flags: u32) -> isize;
    }
    let deadline = std::time::Instant::now() + DEADLINE;
    loop {
        let (_reader, writer) = io::pipe().expect("an empty observation pipe");
        // Linux `tee` leaves the source bytes queued, so the final byte stays blocked when the pipe is full.
        let count = tee(output.as_raw_fd(), writer.as_raw_fd(), needed, 0);
        let count = usize::try_from(count).expect("the prefilled pipe can be observed");
        if count == needed {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "only {count}/{needed} bytes queued"
        );
        thread::yield_now();
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_inputs_end_ends_the_link_while_its_end_frame_waits_on_a_full_output() {
    for long_document in [false, true] {
        let case = Case::new("link-outside-end");
        let mut acts = vec![Act::Wait];
        if long_document {
            acts.push(Act::Result("d".repeat(DOCUMENT_MAX)));
        }
        acts.push(Act::End("end_turn".to_owned()));
        let launched = launched(&case, session(&case, &acts));
        let fifo = guarded("the program's start", &launched.fifo);
        let size = one_page(&launched.output);
        let length = if long_document && RESULT_FLAGS_KNOWN {
            DOCUMENT_MAX + 1
        } else {
            1
        };
        // The header fits, while the complete frame needs at least one byte more than the remaining space.
        let padding = size.saturating_sub(5 + length - 1).max(1);
        let path = format!("/proc/self/fd/{}", launched.output.as_raw_fd());
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .write_all(&vec![0; padding])
            .unwrap();
        released(&case);
        let mut output = launched.output;
        wait_for_queued_bytes(&output, padding + 5);
        drop(launched.input);
        Linked::gone(fifo);
        assert_eq!(launched.child.ended().status.code(), Some(1));
        let mut bytes = Vec::new();
        output.read_to_end(&mut bytes).unwrap();
        let frame = &bytes[padding..];
        assert_eq!(frame[0], 2);
        assert_eq!(&frame[1..5], &u32::try_from(length).unwrap().to_le_bytes());
        assert!(frame.len() < 5 + length, "the output held the whole frame");
        case.finish();
    }
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn an_end_frame_with_no_reader_ends_the_link_with_the_failed_status() {
    let case = Case::new("link-closed-output");
    let acts = [Act::Wait, Act::End("end_turn".to_owned())];
    let launched = launched(&case, session(&case, &acts));
    let fifo = guarded("the program's start", &launched.fifo);
    drop(launched.output);
    released(&case);
    Linked::gone(fifo);
    assert_eq!(launched.child.ended().status.code(), Some(1));
    case.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn the_inputs_end_ends_the_link_while_a_call_frame_waits_on_a_full_output() {
    let case = Case::new("link-outside-full");
    let Launched {
        child,
        input,
        output,
        fifo,
    } = launched(&case, session(&case, &[Act::Ask(BODY_MAX)]));
    let fifo = guarded("the program's start", &fifo);
    let (kind, length, output) = begun(output);
    assert_eq!((kind, length), (1, BODY_MAX));
    drop(input);
    Linked::gone(fifo);
    assert_eq!(child.ended().status.code(), Some(1));
    assert!(rest(output) < BODY_MAX, "the output held the whole body");
    case.finish();
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_body_cut_short_of_its_stated_length_ends_the_link_as_a_failed_turn() {
    let linked = Linked::new("link-cut", &[Act::Cut, Act::Hang]);
    let fifo = guarded("the program's start", &linked.fifo);
    let fifo = marked(fifo);
    assert_eq!(linked.failed(), ProgramEnd::Killed);
    closed(&linked.frames);
    Linked::gone(fifo);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    linked.case.finish();
}

const KILL: Option<u32> = if cfg!(any(target_arch = "aarch64", target_arch = "riscv64")) {
    Some(129)
} else if cfg!(all(target_arch = "x86_64", target_pointer_width = "32")) {
    Some(0x4000_0000 + 62)
} else if cfg!(target_arch = "x86_64") {
    Some(62)
} else if cfg!(any(target_arch = "arm", target_arch = "x86")) {
    Some(37)
} else {
    None
};

fn refuse_kill(link: &mut Command, kill: u32) {
    #[repr(C)]
    struct Step(u16, u8, u8, u32);
    #[repr(C)]
    struct Filter(u16, *const Step);
    unsafe extern "C" {
        fn prctl(option: i32, ...) -> i32;
    }
    const NO_NEW_PRIVS: i32 = 38;
    const SECCOMP: i32 = 22;
    const BY_FILTER: usize = 2;
    const EPERM: u32 = 1;
    const STEPS: u16 = 4;
    let install = move || {
        let steps: [Step; STEPS as usize] = [
            Step(0x20, 0, 0, 0),
            Step(0x15, 0, 1, kill),
            Step(0x06, 0, 0, 0x0005_0000 | EPERM),
            Step(0x06, 0, 0, 0x7fff_0000),
        ];
        let filter = Filter(STEPS, steps.as_ptr());
        // SAFETY: `filter` and `steps` outlive both calls, and the closure allocates nothing between fork and exec.
        let set = unsafe {
            prctl(NO_NEW_PRIVS, 1_usize, 0_usize, 0_usize, 0_usize) == 0
                && prctl(SECCOMP, BY_FILTER, &raw const filter) == 0
        };
        set.then_some(()).ok_or_else(io::Error::last_os_error)
    };
    // SAFETY: `install` makes two system calls and touches no lock and no heap.
    unsafe { std::os::unix::process::CommandExt::pre_exec(link, install) };
}

fn unkilled(name: &str, acts: &[Act]) -> Linked {
    let kill = KILL.expect("the number of the system call kill");
    let mut probe = Command::new("/bin/true");
    refuse_kill(&mut probe, kill);
    let probed = probe.status();
    let taken = probed.as_ref().is_ok_and(|status| status.success());
    assert!(
        taken,
        "the case needs a kernel that takes a seccomp filter from a process with no privilege: {probed:?}"
    );
    let case = Case::new(name);
    let mut link = session(&case, acts);
    refuse_kill(&mut link, kill);
    Linked::of(case, link)
}

#[test]
#[cfg_attr(
    all(
        feature = "test-no-unit",
        not(any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv64",
            target_arch = "x86",
            target_arch = "x86_64"
        ))
    ),
    ignore = "the case knows the number of kill on aarch64, arm, riscv64, x86 and x86_64"
)]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_refused_kill_keeps_an_ended_programs_reason_and_holds_no_end_from_outside() {
    let acts = [
        Act::Result(DOCUMENT.to_owned()),
        Act::Last("end_turn".to_owned()),
    ];
    let linked = unkilled("link-unkilled-ended", &acts);
    let fifo = guarded("the program's start", &linked.fifo);
    let end = expected_end(TurnEnd::EndTurn, DOCUMENT);
    assert_eq!(linked.frame(), end);
    closed(&linked.frames);
    Linked::gone(fifo);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    assert_zombie(&linked.case);
    linked.case.finish();

    let linked = unkilled("link-unkilled-outside", &[Act::Ask(1), Act::Wait]);
    let fifo = guarded("the program's start", &linked.fifo);
    assert_eq!(linked.frame(), LinkFrame::Call(b"b".to_vec()));
    drop(linked.input);
    closed(&linked.frames);
    assert_eq!(linked.child.ended().status.code(), Some(1));
    released(&linked.case);
    Linked::gone(fifo);
    linked.case.finish();
}

fn assert_zombie(case: &Case) {
    let ended = fs::read_to_string(place(case).join(agent::ENDED));
    let ended = ended.expect("the program's last state");
    assert_eq!(ended, agent::ZOMBIE, "the link holds the program's id");
}

#[test]
#[cfg_attr(
    all(
        feature = "test-no-unit",
        not(any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv64",
            target_arch = "x86",
            target_arch = "x86_64"
        ))
    ),
    ignore = "the case knows the number of kill on aarch64, arm, riscv64, x86 and x86_64"
)]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_program_that_the_link_may_not_kill_ends_the_session_as_a_failed_turn() {
    let acts = [
        Act::Result(DOCUMENT.to_owned()),
        Act::End("end_turn".to_owned()),
        Act::Wait,
    ];
    let linked = unkilled("link-unkilled", &acts);
    let fifo = guarded("the program's start", &linked.fifo);
    assert_eq!(linked.frame(), LinkFrame::End(TurnEnd::Failed, Vec::new()));
    closed(&linked.frames);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    assert_document(&linked.case);
    released(&linked.case);
    Linked::gone(fifo);
    linked.case.finish();
}

fn ignore_sigchld(link: &mut Command) {
    unsafe extern "C" {
        fn signal(number: i32, action: usize) -> usize;
    }
    const SIGCHLD: i32 = if cfg!(any(
        target_arch = "mips",
        target_arch = "mips32r6",
        target_arch = "mips64",
        target_arch = "mips64r6"
    )) {
        18
    } else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
        20
    } else {
        17
    };
    const IGNORE: usize = 1;
    let install = || {
        // SAFETY: `signal` is async-signal-safe, and `SIG_IGN` is a valid action for `SIGCHLD`.
        let previous = unsafe { signal(SIGCHLD, IGNORE) };
        let set = previous != usize::MAX;
        set.then_some(()).ok_or_else(io::Error::last_os_error)
    };
    // SAFETY: `install` calls only the async-signal-safe `signal` function.
    unsafe { std::os::unix::process::CommandExt::pre_exec(link, install) };
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn a_stop_reason_hands_the_document_where_the_link_inherits_an_ignored_sigchld() {
    let reason = || "end_turn".to_owned();
    for (name, last) in [
        ("link-sigchld-killed", Act::End(reason())),
        ("link-sigchld-exited", Act::Last(reason())),
    ] {
        let exits = matches!(last, Act::Last(_));
        let case = Case::new(name);
        let mut link = session(&case, &[Act::Result(DOCUMENT.to_owned()), last]);
        ignore_sigchld(&mut link);
        let linked = Linked::of(case, link);
        let fifo = guarded("the program's start", &linked.fifo);
        let end = expected_end(TurnEnd::EndTurn, DOCUMENT);
        assert_eq!(linked.frame(), end, "{name}");
        closed(&linked.frames);
        Linked::gone(fifo);
        assert_eq!(linked.child.ended().status.code(), Some(0), "{name}");
        if exits {
            assert_zombie(&linked.case);
        }
        linked.case.finish();
    }
}

fn runs_in(place: &Path) -> bool {
    let processes = fs::read_dir("/proc").expect("the process table");
    let mut dirs = processes.map(|process| process.expect("an entry").path().join("cwd"));
    dirs.any(|dir| fs::read_link(dir).is_ok_and(|dir| dir == place))
}

fn refused(case: Case, mut link: Command, line: &str) {
    link.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let ran = Child::grouped(link, "link").ended();
    let program = runs_in(&place(&case));
    if program {
        let fifo = fifo(&case);
        drop(guarded(
            "the program's start",
            &started(move || File::open(fifo)),
        ));
    }
    assert!(!program, "no program runs behind the link's exit");
    assert_eq!(ran.stdout, b"", "no frame");
    let found = String::from_utf8(ran.stderr).expect("a text");
    assert_eq!(found, format!("{line}\n"));
    assert_eq!(ran.status.code(), Some(1));
    assert!(!place(&case).join(agent::REPORT).exists(), "no report");
    case.finish();
}

fn ended() -> [Act; 1] {
    [Act::End("end_turn".to_owned())]
}

#[test]
fn the_link_starts_nothing_where_the_test_variable_does_not_hold_1() {
    for value in [
        None,
        Some("0"),
        Some(""),
        Some("true"),
        Some("01"),
        Some("10"),
    ] {
        println!("the variable at {value:?}");
        let case = Case::new("link-refused");
        let mut link = session(&case, &ended());
        if let Some(value) = value {
            link.env(VARIABLE, value);
        }
        live::unadmitted(case, link);
    }
}

#[cfg(not(feature = "test-no-unit"))]
#[test]
fn a_build_without_the_test_switch_answers_the_variable_at_1_as_it_answers_none() {
    const TASK: &str = "0123456789abcdef0123456789abcdef";
    #[cfg(feature = "runner-child")]
    let (reply, no_unit, in_unit) = {
        use tod_core::records::{CompartmentId, ScopeId, Serves, Task, TaskId, Timestamp};
        use tod_core::run::RunReply;
        use tod_core::verbs::WakeContext;

        let at = Timestamp::from_millis(5);
        let (scope, task) = (ScopeId::STORE, TaskId::mint(at, 1).expect("an id"));
        let row = Task::new(task, Serves::Goal, scope, CompartmentId::of(scope), at);
        let context = WakeContext::new(row, vec![], vec![], vec![], vec![]);
        let reply = RunReply::WakeContext(context);
        let reply = tod_runner_child::wire::reply_frame(&reply).expect("the context encodes");
        let no_unit = "tod peer: no session runs outside a test\n".to_owned();
        let in_unit = format!("tod peer: task {TASK} ended with no result: host\n");
        (reply, no_unit, in_unit)
    };
    #[cfg(not(feature = "runner-child"))]
    let (reply, no_unit, in_unit) = {
        let line = "tod peer: this build holds no child-process runner\n".to_owned();
        (Vec::new(), line.clone(), line)
    };
    let case = Case::new("link-no-switch");
    let dirs = ["session", "place"].map(|name| case.root().join(name));
    for dir in &dirs {
        fs::create_dir(dir).expect("a directory of the line");
    }
    let absent = case.root().join(TASK);
    let inputs = [Path::new("--inputs"), &absent];
    let unit = ["--wrap", "/w", "--hide", "/h", "--cover", "/c"].map(Path::new);
    let both = [&inputs[..], &unit].concat();
    let lines: [(&str, &[&Path], &[u8]); 4] = [
        ("link", &[], &[]),
        ("peer", &[], &reply),
        ("peer", &inputs, &[]),
        ("peer", &both, &[]),
    ];
    let answered = |value: Option<&str>| {
        lines.map(|(word, options, sent)| {
            let (given, mut input) = io::pipe().expect("a pipe");
            input.write_all(sent).expect("the pipe holds the input");
            let mut tod = Command::new(env!("CARGO_BIN_EXE_tod"));
            tod.arg(word).args(&dirs).args(options);
            tod.args(["--", "/bin/true"]).env_remove(VARIABLE);
            tod.envs(value.map(|value| (VARIABLE, value))).stdin(given);
            tod.stdout(Stdio::piped()).stderr(Stdio::piped());
            drop(input);
            let ran = Child::grouped(tod, word).ended();
            let errors = String::from_utf8(ran.stderr).expect("a text");
            (errors, ran.stdout, ran.status.code())
        })
    };
    let none = answered(None);
    assert_eq!(answered(Some("1")), none);
    let link = "tod link: the peer admitted no session\n".to_owned();
    let expected = [link, no_unit.clone(), no_unit, in_unit];
    assert_eq!(none.map(|(errors, ..)| errors), expected);
    case.finish();
}

#[cfg(not(feature = "test-no-unit"))]
#[test]
fn a_build_without_the_test_switch_answers_each_value_as_none_beside_unit_settings_too() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let inputs = ["--inputs", "/absent/0123456789abcdef0123456789abcdef"];
    let unit = [
        "--wrap",
        "/absent/w",
        "--hide",
        "/absent/h",
        "--cover",
        "/absent/c",
    ];
    let lines = [("link", &[][..]), ("peer", &inputs), ("peer", &unit)];
    let answered = |value: Option<&[u8]>| {
        lines.map(|(word, options)| {
            let mut tod = Command::new(env!("CARGO_BIN_EXE_tod"));
            tod.args([word, "/absent/s", "/absent/p"]).args(options);
            tod.args(["--", "/bin/true"]).env_remove(VARIABLE);
            tod.envs(value.map(|value| (VARIABLE, OsStr::from_bytes(value))));
            tod.stdin(Stdio::null());
            tod.stdout(Stdio::piped()).stderr(Stdio::piped());
            let ran = Child::grouped(tod, word).ended();
            let errors = String::from_utf8(ran.stderr).expect("a text");
            (errors, ran.stdout, ran.status.code())
        })
    };
    let none = answered(None);
    for value in [&b"1"[..], b"0", b"true", b"1 ", b"\xff", b""] {
        assert_eq!(answered(Some(value)), none, "{value:?}");
    }
    let link = "tod link: the peer admitted no session\n";
    let expected = if cfg!(feature = "runner-child") {
        [link, "tod peer: no session runs outside a test\n", ""]
    } else {
        let line = "tod peer: this build holds no child-process runner\n";
        [link, line, line]
    };
    let found = none.map(|(errors, _, status)| (errors, status));
    let expected = expected.map(|line| (line.to_owned(), Some(1)));
    assert_eq!(found, expected, "the variable unset");
}

#[cfg(not(feature = "test-no-unit"))]
fn library_run(case_name: &str) -> (String, u64) {
    use std::io::Seek;

    let case = Case::new("link-library-run");
    let path = case.root().join("input");
    fs::write(&path, "an input").expect("the input");
    let mut input = File::open(&path).expect("the input opens");
    let mut run = support::rerun(case_name, "run", case.root(), &[]);
    run.stdin(input.try_clone().expect("a second handle"));
    run.stdout(Stdio::piped()).stderr(Stdio::piped());
    let ran = Child::grouped(run, case_name).ended();
    let read = input.stream_position().expect("the shared offset");
    case.finish();
    (String::from_utf8(ran.stderr).expect("a text"), read)
}

#[cfg(not(feature = "test-no-unit"))]
#[test]
fn a_build_without_the_test_switch_ends_the_links_run_at_its_admission_where_test_is_true() {
    if support::role().is_some() {
        let link = tod::cli::Link {
            session: "absent".into(),
            place: "absent".into(),
            port: None,
            limit: None,
            pairs: Vec::new(),
            program: "/bin/true".to_owned(),
            words: Vec::new(),
        };
        let Err(unstarted) = tod::link::run::run(link, true);
        return eprintln!("{unstarted:?}");
    }
    let name =
        "a_build_without_the_test_switch_ends_the_links_run_at_its_admission_where_test_is_true";
    assert_eq!(library_run(name).0, "Unadmitted\n");
}

#[cfg(all(feature = "runner-child", not(feature = "test-no-unit")))]
#[test]
fn a_build_without_the_test_switch_refuses_the_peers_run_ahead_of_its_input_where_test_is_true() {
    use tod::peer::{LinkProcess, host};
    use tod_core::records::{TaskId, Timestamp};

    if support::role().is_some() {
        let snapshot = tod::triage::inputs::Snapshot::from(None);
        fs::write("inputs", snapshot.into_bytes()).expect("the inputs file");
        let link = LinkProcess {
            image: "/absent/tod".into(),
            words: Vec::new(),
        };
        let inputs = tod::cli::Inputs {
            file: "inputs".into(),
            task: TaskId::mint(Timestamp::from_millis(5), 1).expect("an id"),
            errors: None,
        };
        let ended = host::run(link, None, Some(inputs), true);
        return eprintln!("{ended:?}");
    }
    let name = "a_build_without_the_test_switch_refuses_the_peers_run_ahead_of_its_input_where_test_is_true";
    assert_eq!(library_run(name), ("OutsideTest\n".to_owned(), 0));
}

#[cfg(all(feature = "agent", not(feature = "test-no-unit")))]
#[test]
fn a_build_without_the_test_switch_refuses_the_variables_name_in_a_value_of_the_agent() {
    use tod::serve::agent::{Names, judged};

    let values = [
        ("TOD_AGENT", "/opt/agent"),
        ("TOD_AGENT_ENV", "LANG=C"),
        ("TOD_UNIT_WRAP", "/usr/bin/wrap"),
    ];
    let given = |at: usize, held: &str| {
        let mut names = Names::default();
        for (name, (_, value)) in names.iter_mut().zip(values) {
            *name = Some(value.into());
        }
        names[at].as_mut().expect("a value").push(held);
        judged(names)
    };
    for (at, (key, _)) in values.into_iter().enumerate() {
        let admitted = Err("agent: TOD_MODEL: absent".to_owned());
        assert_eq!(given(at, " A=1"), admitted, "{key}");
        let refused = Err(format!("agent: {key}: outside its form"));
        assert_eq!(given(at, &format!(" A={VARIABLE}=1")), refused);
    }
}

#[test]
fn a_refused_link_opens_no_prompt_that_would_block_it() {
    let case = Case::new("link-refused-prompt");
    let link = session(&case, &ended());
    fs::remove_file(prompt(&case)).expect("the prompt is removed");
    mkfifo(&prompt(&case));
    live::unadmitted(case, link);
}

#[test]
#[cfg_attr(not(feature = "test-no-unit"), ignore = "needs feature test-no-unit")]
fn an_unread_prompt_and_an_absent_program_each_write_their_line_and_no_frame() {
    let case = Case::new("link-no-prompt");
    let mut link = session(&case, &ended());
    fs::remove_file(prompt(&case)).expect("the prompt is removed");
    link.env(VARIABLE, "1");
    refused(case, link, "tod link: the prompt did not read");
    let case = Case::new("link-no-program");
    let mut link = word(&case);
    link.arg(case.root().join("absent")).env(VARIABLE, "1");
    refused(case, link, "tod link: the program did not start");
}
