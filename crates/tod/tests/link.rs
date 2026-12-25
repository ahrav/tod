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
const OUTSIDE: &str = "tod link: no session runs outside a test";

const _: () = assert!(agent::HANG.as_secs() >= 8 * DEADLINE.as_secs());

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
            "post /messages HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /Messages HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /messages?a=1 HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
            "POST /messages/ HTTP/1.1\r\ncontent-length: 1\r\n\r\nx",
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
            "pub fn link_listener() -> io::Result<(TcpListener, u16)> {",
            "let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;",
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

fn word(case: &Case) -> Command {
    let session = case.root().join("session");
    fs::create_dir(&session).expect("the session directory");
    fs::create_dir(place(case)).expect("the working place");
    fs::write(prompt(case), PROMPT).expect("the prompt");
    mkfifo(&fifo(case));
    mkfifo(&place(case).join(agent::GATE));
    let mut link = Command::new(env!("CARGO_BIN_EXE_tod"));
    link.arg("link").args([session, place(case)]);
    link.args(agent::pairs()).arg("--");
    link.env_remove(VARIABLE).env(CANARY, "a value of the host");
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
        assert!(result(&place) == Some(document), "the bound");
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
fn a_failed_turn_ends_the_program_and_hands_no_document() {
    let acts = [
        Act::Result(DOCUMENT.to_owned()),
        Act::Say("a line of plain text".to_owned()),
        Act::Hang,
    ];
    let linked = Linked::new("link-failed", &acts);
    let fifo = guarded("the program's start", &linked.fifo);
    assert_eq!(linked.frame(), LinkFrame::End(TurnEnd::Failed, Vec::new()));
    closed(&linked.frames);
    Linked::gone(fifo);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    assert_document(&linked.case);
    linked.case.finish();
}

fn assert_document(case: &Case) {
    let document = fs::read_to_string(place(case).join("result.json"));
    assert_eq!(document.expect("the program's document"), DOCUMENT);
}

fn released(case: &Case) {
    let gate = place(case).join(agent::GATE);
    let opened = started(move || File::options().write(true).open(gate));
    drop(guarded("the program at its gate", &opened).expect("the gate opens"));
}

#[test]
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
        let end = LinkFrame::End(TurnEnd::EndTurn, DOCUMENT.into());
        assert_eq!(linked.frame(), end, "{name}");
        closed(&linked.frames);
        Linked::gone(fifo);
        assert_eq!(linked.child.ended().status.code(), Some(0), "{name}");
        linked.case.finish();
    }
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
fn the_inputs_end_ends_the_link_while_a_call_frame_waits_on_a_full_output() {
    let case = Case::new("link-outside-full");
    let Launched {
        child,
        input,
        mut output,
        fifo,
    } = launched(&case, session(&case, &[Act::Ask(BODY_MAX)]));
    let fifo = guarded("the program's start", &fifo);
    let header = started(move || {
        let mut header = [0; 5];
        output.read_exact(&mut header).map(|()| (header, output))
    });
    let header = guarded("the call frame's header", &header);
    let ([kind, length @ ..], mut output) = header.expect("five bytes");
    let length = usize::try_from(u32::from_le_bytes(length));
    assert_eq!((kind, length), (1, Ok(BODY_MAX)));
    drop(input);
    Linked::gone(fifo);
    assert_eq!(child.ended().status.code(), Some(1));
    let rest = started(move || output.read_to_end(&mut Vec::new()));
    let rest = guarded("the output's rest", &rest).expect("the output reads");
    assert!(rest < BODY_MAX, "the output held the whole body");
    case.finish();
}

#[test]
fn a_body_cut_short_of_its_stated_length_ends_the_link_as_a_failed_turn() {
    let linked = Linked::new("link-cut", &[Act::Cut, Act::Hang]);
    let fifo = guarded("the program's start", &linked.fifo);
    let fifo = marked(fifo);
    assert_eq!(linked.frame(), LinkFrame::End(TurnEnd::Failed, Vec::new()));
    closed(&linked.frames);
    Linked::gone(fifo);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    linked.case.finish();
}

const KILL: Option<u32> = if cfg!(any(target_arch = "aarch64", target_arch = "riscv64")) {
    Some(129)
} else if cfg!(target_arch = "x86_64") {
    Some(62)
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
    let install = move || {
        let steps = [
            Step(0x20, 0, 0, 0),
            Step(0x15, 0, 1, kill),
            Step(0x06, 0, 0, 0x0005_0000 | EPERM),
            Step(0x06, 0, 0, 0x7fff_0000),
        ];
        let filter = Filter(4, steps.as_ptr());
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

#[test]
fn a_program_that_the_link_may_not_kill_ends_the_session_as_a_failed_turn() {
    let Some(kill) = KILL else {
        return;
    };
    let acts = [
        Act::Result(DOCUMENT.to_owned()),
        Act::End("end_turn".to_owned()),
        Act::Wait,
    ];
    let case = Case::new("link-unkilled");
    let mut link = session(&case, &acts);
    refuse_kill(&mut link, kill);
    let linked = Linked::of(case, link);
    let fifo = guarded("the program's start", &linked.fifo);
    assert_eq!(linked.frame(), LinkFrame::End(TurnEnd::Failed, Vec::new()));
    closed(&linked.frames);
    assert_eq!(linked.child.ended().status.code(), Some(0));
    assert_document(&linked.case);
    released(&linked.case);
    Linked::gone(fifo);
    linked.case.finish();
}

#[test]
fn a_stop_reason_hands_the_document_where_the_link_inherits_an_ignored_sigchld() {
    let reason = || "end_turn".to_owned();
    for (name, last) in [
        ("link-sigchld-killed", Act::End(reason())),
        ("link-sigchld-exited", Act::Last(reason())),
    ] {
        let case = Case::new(name);
        let link = session(&case, &[Act::Result(DOCUMENT.to_owned()), last]);
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", "trap '' CHLD; exec \"$0\" \"$@\""]);
        shell.arg(link.get_program()).args(link.get_args());
        let linked = Linked::of(case, shell);
        let fifo = guarded("the program's start", &linked.fifo);
        let end = LinkFrame::End(TurnEnd::EndTurn, DOCUMENT.into());
        assert_eq!(linked.frame(), end, "{name}");
        closed(&linked.frames);
        Linked::gone(fifo);
        assert_eq!(linked.child.ended().status.code(), Some(0), "{name}");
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
        refused(case, link, OUTSIDE);
    }
}

#[test]
fn a_refused_link_opens_no_prompt_that_would_block_it() {
    let case = Case::new("link-refused-prompt");
    let link = session(&case, &ended());
    fs::remove_file(prompt(&case)).expect("the prompt is removed");
    mkfifo(&prompt(&case));
    refused(case, link, OUTSIDE);
}

#[test]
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
