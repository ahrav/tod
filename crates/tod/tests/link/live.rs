use std::ffi::OsString;
use std::net::TcpListener;

use tod::link::read_names;

use super::*;

const UNADMITTED: &str = "tod link: the peer admitted no session";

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
        let mut link = placed(&case);
        if let Some(port) = port {
            link.args(["--port", &port.to_string()]);
        }
        link.args(agent::pairs()).arg("--").args(program);
        link.env_remove(VARIABLE);
        Self::of(case, link)
    }

    fn of(case: Case, mut link: Command) -> Self {
        let (given, answers) = io::pipe().expect("a pipe");
        let (frames, taken) = io::pipe().expect("a pipe");
        let (errors, written) = io::pipe().expect("a pipe");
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
        self.child
            .attach(support::OUT, self.frames, support::CAPTURE);
        self.child
            .attach(support::ERR, self.errors, support::CAPTURE);
        let ran = self.child.ended();
        let errors = String::from_utf8(ran.stderr).expect("the link's line");
        assert_eq!(errors, format!("{line}\n"));
        assert_eq!(ran.stdout, b"", "the output's end");
        assert_eq!(ran.status.code(), Some(1), "{line}");
        let place = place(&self.case);
        assert!(!runs_in(&place), "no program runs behind the link's exit");
        assert!(!place.join(agent::REPORT).exists(), "no report");
        self.case.finish();
    }

    fn reported(&mut self) {
        let mut frames = self.frames.try_clone().expect("the output's pipe");
        let first = started(move || read_names(&mut frames));
        let names = guarded("the link's first frame", &first).expect("the link's first frame");
        let own = ["user", "mnt", "net", "pid"].map(|kind| {
            let name = fs::read_link(format!("/proc/self/ns/{kind}")).expect("a namespace");
            format!("{}\n", name.display())
        });
        assert_eq!(String::from_utf8(names), Ok(own.concat()));
        let program = runs_in(&place(&self.case));
        assert!(!program, "no program runs ahead of the answer");
    }
}

pub fn unadmitted(case: Case, link: Command) {
    let mut live = Live::of(case, link);
    live.reported();
    live.refused(UNADMITTED);
}

fn refusal_probe() -> Vec<OsString> {
    vec!["/usr/bin/touch".into(), agent::REPORT.into()]
}

fn held_port() -> TcpListener {
    let range = fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range");
    let range = range.expect("the range of ports that a bind at port 0 draws from");
    let ends: Vec<u16> = range
        .split_whitespace()
        .map(|end| end.parse().expect("a port"))
        .collect();
    let [low, high] = ends[..] else {
        panic!("the range's two ends: {range}");
    };
    reserve_port(low..=high)
}

fn reserve_port(range: std::ops::RangeInclusive<u16>) -> TcpListener {
    let first = 1024 + (std::process::id() % (65536 - 1024)) as u16;
    (first..=u16::MAX)
        .chain(1024..first)
        .filter(|port| !range.contains(port))
        .chain([0])
        .find_map(|port| TcpListener::bind(("127.0.0.1", port)).ok())
        .expect("a free loopback port")
}

#[test]
fn the_named_port_remains_available_with_a_full_ephemeral_range() {
    let held = reserve_port(1024..=u16::MAX);
    assert_ne!(held.local_addr().expect("the held address").port(), 0);
}

#[test]
fn a_live_link_reports_its_names_and_runs_its_session_behind_one_empty_answer() {
    within(|| {
        for held in [Some(held_port()), None] {
            let port = held.as_ref().map(|held| {
                let bound = held.local_addr().expect("the held port");
                bound.port()
            });
            let post = Act::Post {
                body: "one".into(),
                answer: "1".into(),
            };
            let end = Act::End("end_turn".into());
            let acts = [post, Act::Result(DOCUMENT.into()), end];
            let program = agent::words("agent", Path::new("/dev/null"), &acts);
            let mut live = Live::new("live-session", port, program);
            live.reported();
            drop(held);
            write_answer(&mut live.answers, b"").expect("the peer's answer");
            let call = read_link(&mut live.frames);
            assert_eq!(call, Ok(LinkFrame::Call(b"one".to_vec())));
            let report = agent::read_report(&place(&live.case));
            let bound = report.env[agent::ADDRESS].strip_prefix("127.0.0.1:");
            let bound = bound.expect("the loopback").parse::<u16>();
            let bound = bound.expect("a port in decimal digits");
            assert_eq!(bound, port.unwrap_or(bound), "the port of the link's words");
            write_answer(&mut live.answers, b"1").expect("the call's answer");
            let end = expected_end(TurnEnd::EndTurn, DOCUMENT);
            assert_eq!(read_link(&mut live.frames), Ok(end));
            assert_eq!(live.frames.read(&mut [0]).expect("the output's end"), 0);
            assert_eq!(live.child.ended().status.code(), Some(0));
            live.case.finish();
        }
    });
}

#[test]
fn a_live_link_on_its_named_port_shapes_a_call_by_its_limit_word() {
    within(|| {
        let held = held_port();
        let port = held.local_addr().expect("the held port").port();
        let post = Act::Post {
            body: "{}".into(),
            answer: "1".into(),
        };
        let end = Act::End("end_turn".into());
        let acts = [post, Act::Result(DOCUMENT.into()), end];
        let case = Case::new("live-limit");
        let mut link = placed(&case);
        link.args(["--port", &port.to_string(), "--output-limit", "2000"]);
        let program = agent::words("agent", Path::new("/dev/null"), &acts);
        link.args(agent::pairs()).arg("--").args(program);
        link.env_remove(VARIABLE);
        let mut live = Live::of(case, link);
        live.reported();
        drop(held);
        write_answer(&mut live.answers, b"").expect("the peer's answer");
        let shaped = br#"{"max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#;
        let call = read_link(&mut live.frames);
        assert_eq!(call, Ok(LinkFrame::Call(shaped.to_vec())));
        let report = agent::read_report(&place(&live.case));
        let address = format!("127.0.0.1:{port}");
        assert_eq!(
            report.env[agent::ADDRESS],
            address,
            "the port of the link's words"
        );
        write_answer(&mut live.answers, b"1").expect("the call's answer");
        let end = expected_end(TurnEnd::EndTurn, DOCUMENT);
        assert_eq!(read_link(&mut live.frames), Ok(end));
        assert_eq!(live.frames.read(&mut [0]).expect("the output's end"), 0);
        assert_eq!(live.child.ended().status.code(), Some(0));
        live.case.finish();
    });
}

fn unadmitted_behind(answer: &[u8], port: u16) {
    let mut live = Live::new("live-unadmitted", Some(port), refusal_probe());
    live.reported();
    let written = live.answers.write_all(answer);
    written.expect("the peer's bytes");
    live.refused(UNADMITTED);
}

#[test]
fn a_live_link_binds_behind_an_empty_answer_alone_and_starts_nothing_on_a_taken_port() {
    within(|| {
        let control = Case::new("live-start-marker");
        let probe = refusal_probe();
        let ran = Command::new(&probe[0])
            .args(&probe[1..])
            .current_dir(control.root())
            .status()
            .expect("the control runs");
        assert!(ran.success());
        assert!(
            control.root().join(agent::REPORT).is_file(),
            "the start marker survives exit"
        );
        control.finish();
        let held = TcpListener::bind(("127.0.0.1", 0)).expect("a port of the case");
        let port = held.local_addr().expect("the port").port();
        let answers = [
            &b""[..],
            b"\x03",
            b"\x03\x01\x00\x00\x00a",
            b"\x04\x00\x00\x00\x00",
        ];
        for answer in answers {
            unadmitted_behind(answer, port);
        }
        let mut live = Live::new("live-taken", Some(port), refusal_probe());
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
            unadmitted_behind(&[kind, 0, 0, 0, 0], port);
        }
    });
}

const NAMESPACES: [&str; 3] = ["--pid", "--fork", "--kill-child"];

#[test]
fn a_live_link_in_a_process_namespace_reports_its_names_under_that_namespaces_procfs_alone() {
    let wrapper = |user: &'static str, own: &[&'static str]| {
        [&["--user", user], &NAMESPACES[..], own].concat()
    };
    let outer = wrapper("--map-current-user", &[]);
    let rooted = wrapper("--map-root-user", &["--mount-proc"]);
    let mounted = wrapper("--map-current-user", &["--mount-proc"]);
    let probe = Command::new("unshare").args(&mounted).arg("true").output();
    if !probe.is_ok_and(|probe| probe.status.success()) {
        support::waived(
            "link-own-procfs",
            "this host gives the process no user and process namespace with a procfs of its own, so the two refusals behind a wrapper and the names under that procfs go unread",
        );
        return;
    }
    within(move || {
        let behind = |name: &str, wrapper: &[&str]| {
            let case = Case::new(name);
            let mut link = placed(&case);
            link.args(agent::pairs()).arg("--").args(refusal_probe());
            let mut wrapped = Command::new("unshare");
            wrapped.args(wrapper).arg(link.get_program());
            wrapped.args(link.get_args()).env_remove(VARIABLE);
            Live::of(case, wrapped)
        };
        let outer = behind("live-outer-procfs", &outer);
        outer.refused("tod link: /proc did not read as the link's own process table");
        let rooted = behind("live-rooted", &rooted);
        rooted.refused("tod link: the link holds a capability");
        let mut live = behind("live-own-procfs", &mounted);
        let names = read_names(&mut live.frames).expect("the link's first frame");
        let names = String::from_utf8(names).expect("four names");
        let lines: Vec<&str> = names.lines().collect();
        assert_eq!(lines.len(), 4, "{names:?}");
        let kinds = [("user", true), ("mnt", true), ("net", false), ("pid", true)];
        for ((kind, made), line) in kinds.into_iter().zip(lines) {
            let own = fs::read_link(format!("/proc/self/ns/{kind}")).expect("a namespace");
            assert!(line.starts_with(&format!("{kind}:[")), "{names:?}");
            assert_eq!(Path::new(line) != own, made, "{kind}: {names:?}");
        }
        live.refused(UNADMITTED);
    });
}

fn live_under(value: &str, port: u16) -> Live {
    let case = Case::new("live-value");
    let mut link = placed(&case);
    link.args(["--port", &port.to_string()]);
    link.args(agent::pairs()).arg("--").args(refusal_probe());
    link.env(VARIABLE, value);
    Live::of(case, link)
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
