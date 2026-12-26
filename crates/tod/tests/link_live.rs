#![cfg(target_os = "linux")]

#[path = "link/agent.rs"]
#[allow(dead_code, reason = "a live session takes a part of the script alone")]
mod agent;
#[path = "service/support.rs"]
mod support;

use std::ffi::OsString;
use std::fs;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::thread;

use agent::Act;
use support::{Case, Child, DEADLINE};
use tod::link::{LinkFrame, TurnEnd, read_link, read_names, write_answer};

const VARIABLE: &str = "TOD_SESSION_TEST_NO_UNIT";
const QUIET: &str = r#"{"act":"quiet"}"#;

#[test]
fn agent() {
    agent::play();
}

fn within(case: impl FnOnce() + Send + 'static) {
    let (sender, ended) = mpsc::channel();
    thread::spawn(move || {
        case();
        let _ = sender.send(());
    });
    let ended = ended.recv_timeout(DEADLINE);
    ended.expect("the case under its guard");
}

struct Live {
    case: Case,
    child: Child,
    answers: PipeWriter,
    frames: PipeReader,
    errors: PipeReader,
}

impl Live {
    fn new(name: &str, port: Option<u16>, program: Vec<OsString>) -> Self {
        let case = Case::new(name);
        let [session, place] = ["session", "place"].map(|at| case.root().join(at));
        fs::create_dir(&session).expect("the session directory");
        fs::create_dir(&place).expect("the working place");
        fs::write(session.join("prompt.md"), "Say what failed.").expect("the prompt");
        let (given, answers) = io::pipe().expect("a pipe");
        let (frames, taken) = io::pipe().expect("a pipe");
        let (errors, written) = io::pipe().expect("a pipe");
        let mut link = Command::new(env!("CARGO_BIN_EXE_tod"));
        link.arg("link").args([session, place]);
        if let Some(port) = port {
            link.args(["--port", &port.to_string()]);
        }
        link.args(agent::pairs()).arg("--").args(program);
        link.env_remove(VARIABLE);
        link.stdin(given).stdout(taken).stderr(written);
        Self {
            child: Child::grouped(link, "link"),
            case,
            answers,
            frames,
            errors,
        }
    }

    fn refused(mut self, line: &str) {
        drop(self.answers);
        let mut errors = String::new();
        let read = self.errors.read_to_string(&mut errors);
        read.expect("the link's line");
        assert_eq!(errors, format!("{line}\n"));
        assert_eq!(self.frames.read(&mut [0]).expect("the output's end"), 0);
        assert_eq!(self.child.ended().status.code(), Some(1), "{line}");
        let place = self.case.root().join("place");
        let processes = fs::read_dir("/proc").expect("the process table");
        let mut dirs = processes.map(|process| process.expect("an entry").path().join("cwd"));
        let program = dirs.any(|dir| fs::read_link(dir).is_ok_and(|dir| dir == place));
        assert!(!program, "no program runs behind the link's exit");
        self.case.finish();
    }

    fn reported(&mut self) {
        let names = read_names(&mut self.frames).expect("the link's first frame");
        let own = ["user", "mnt", "net", "pid"].map(|kind| {
            let name = fs::read_link(format!("/proc/self/ns/{kind}")).expect("a namespace");
            format!("{}\n", name.display())
        });
        assert_eq!(String::from_utf8(names), Ok(own.concat()));
    }
}

fn staying() -> Vec<OsString> {
    vec![
        "/usr/bin/sleep".into(),
        agent::HANG.as_secs().to_string().into(),
    ]
}

fn free_port() -> u16 {
    let first = 10_000 + u16::try_from(std::process::id() % 20_000).expect("a port");
    let free = |port: &u16| TcpListener::bind(("127.0.0.1", *port)).is_ok();
    (first..32_768).find(free).expect("a free port")
}

#[test]
fn a_live_link_reports_its_names_and_runs_its_session_behind_one_empty_answer() {
    within(|| {
        for port in [Some(free_port()), None] {
            let post = Act::Post {
                body: "one".into(),
                answer: "1".into(),
            };
            let end = Act::End("end_turn".into());
            let acts = [post, Act::Result(QUIET.into()), end];
            let program = agent::words("agent", Path::new("/dev/null"), &acts);
            let mut live = Live::new("live-session", port, program);
            live.reported();
            write_answer(&mut live.answers, b"").expect("the peer's answer");
            let call = read_link(&mut live.frames);
            assert_eq!(call, Ok(LinkFrame::Call(b"one".to_vec())));
            let report = agent::read_report(&live.case.root().join("place"));
            let bound = report.env[agent::ADDRESS].strip_prefix("127.0.0.1:");
            let bound = bound.expect("the loopback").parse::<u16>();
            let bound = bound.expect("a port in decimal digits");
            assert_eq!(bound, port.unwrap_or(bound), "the port of the link's words");
            write_answer(&mut live.answers, b"1").expect("the call's answer");
            let end = LinkFrame::End(TurnEnd::EndTurn, QUIET.into());
            assert_eq!(read_link(&mut live.frames), Ok(end));
            assert_eq!(live.frames.read(&mut [0]).expect("the output's end"), 0);
            assert_eq!(live.child.ended().status.code(), Some(0));
            live.case.finish();
        }
    });
}

#[test]
fn a_live_link_binds_behind_an_empty_answer_alone_and_starts_nothing_on_a_taken_port() {
    within(|| {
        let held = TcpListener::bind(("127.0.0.1", 0)).expect("a port of the case");
        let port = held.local_addr().expect("the port").port();
        let answers = [
            &b""[..],
            b"\x03",
            b"\x03\x01\x00\x00\x00a",
            b"\x04\x00\x00\x00\x00",
        ];
        for answer in answers {
            let mut live = Live::new("live-unadmitted", Some(port), staying());
            live.reported();
            let written = live.answers.write_all(answer);
            written.expect("the peer's bytes");
            live.refused("tod link: the peer admitted no session");
        }
        let mut live = Live::new("live-taken", Some(port), staying());
        live.reported();
        write_answer(&mut live.answers, b"").expect("the peer's answer");
        live.refused("tod link: the listener did not bind");
    });
}

#[test]
fn a_live_link_takes_no_empty_frame_of_another_kind_as_its_answer() {
    within(|| {
        let held = TcpListener::bind(("127.0.0.1", 0)).expect("a port of the case");
        let port = held.local_addr().expect("the port").port();
        for kind in [0, 1, 2, 5, 255] {
            let mut live = Live::new("live-other-kind", Some(port), staying());
            live.reported();
            let written = live.answers.write_all(&[kind, 0, 0, 0, 0]);
            written.expect("the peer's bytes");
            live.refused("tod link: the peer admitted no session");
        }
    });
}

fn live_under(value: &str, port: u16) -> Live {
    let case = Case::new("live-value");
    let [session, place] = ["session", "place"].map(|at| case.root().join(at));
    fs::create_dir(&session).expect("the session directory");
    fs::create_dir(&place).expect("the working place");
    fs::write(session.join("prompt.md"), "Say what failed.").expect("the prompt");
    let (given, answers) = io::pipe().expect("a pipe");
    let (frames, taken) = io::pipe().expect("a pipe");
    let (errors, written) = io::pipe().expect("a pipe");
    let mut link = Command::new(env!("CARGO_BIN_EXE_tod"));
    link.arg("link").args([session, place]);
    link.args(["--port", &port.to_string()]);
    link.args(agent::pairs()).arg("--").args(staying());
    link.env(VARIABLE, value);
    link.stdin(given).stdout(taken).stderr(written);
    Live {
        child: Child::grouped(link, "link"),
        case,
        answers,
        frames,
        errors,
    }
}

#[test]
fn a_link_under_a_value_that_only_resembles_1_reports_its_names_and_binds_nothing() {
    within(|| {
        let held = TcpListener::bind(("127.0.0.1", 0)).expect("a port of the case");
        let port = held.local_addr().expect("the port").port();
        let values = [
            " 1", "1 ", "1\n", "\t1", "+1", "1.0", "1x", "yes", "on", "y", "t", "TRUE", "True", "2",
        ];
        for value in values {
            let mut live = live_under(value, port);
            live.reported();
            live.refused("tod link: the peer admitted no session");
        }
    });
}
