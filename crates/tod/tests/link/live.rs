use std::ffi::OsString;
use std::net::TcpListener;
use std::os::unix::fs::MetadataExt;
use std::panic::{self, AssertUnwindSafe};

use tod::link::{names, read_names};

use super::*;

const UNADMITTED: &str = "tod link: the peer admitted no session";
const UNBOUND: &str = "tod link: the listener did not bind";
const PORTS: usize = 5;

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
        assert_eq!(String::from_utf8(names), Ok(own.concat() + &root()));
        let program = runs_in(&place(&self.case));
        assert!(!program, "no program runs ahead of the answer");
    }

    fn admitted(&mut self) -> Result<LinkFrame, FrameFault> {
        write_answer(&mut self.answers, b"").expect("the peer's answer");
        read_link(&mut self.frames)
    }
}

/// The lines behind the four names, read by this process.
fn root() -> String {
    let made = fs::metadata("/").expect("this process's `/`");
    let keys = ["open", "absent"][usize::from(tod_host_os::keys::absent())];
    let run = ["held", "bare"][usize::from(names::bare("/run".as_ref()))];
    let (device, inode) = (made.dev(), made.ino());
    format!("root:[{device}:{inode}]\nkeys:{keys}\nrun:{run}\n")
}

pub fn unadmitted(case: Case, link: Command) {
    let mut live = Live::of(case, link);
    live.reported();
    live.refused(UNADMITTED);
}

fn refusal_probe() -> Vec<OsString> {
    vec!["/usr/bin/touch".into(), agent::REPORT.into()]
}

fn held_port(past: &[u16]) -> TcpListener {
    let range = fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range");
    let range = range.expect("the range of ports that a bind at port 0 draws from");
    let ends: Vec<u16> = range
        .split_whitespace()
        .map(|end| end.parse().expect("a port"))
        .collect();
    let [low, high] = ends[..] else {
        panic!("the range's two ends: {range}");
    };
    reserve_port(low..=high, past)
}

fn reserve_port(range: std::ops::RangeInclusive<u16>, past: &[u16]) -> TcpListener {
    let first = 1024 + (std::process::id() % (65536 - 1024)) as u16;
    (first..=u16::MAX)
        .chain(1024..first)
        .filter(|port| !range.contains(port) && !past.contains(port))
        .chain([0])
        .find_map(|port| TcpListener::bind(("127.0.0.1", port)).ok())
        .expect("a free loopback port")
}

/// Between `drop(held)` and the link's own bind another process can take the port. The link's `UNBOUND` line stands
/// for every error of its bind, so the case binds the port itself: `AddrInUse` alone earns another of the `PORTS` starts.
fn on_a_named_port(
    start: impl Fn(u16) -> Live,
    mut freed: impl FnMut(&Live, u16),
) -> (Live, u16, Result<LinkFrame, FrameFault>) {
    let mut past = Vec::new();
    while past.len() < PORTS {
        let held = held_port(&past);
        let port = held.local_addr().expect("the held port").port();
        past.push(port);
        let mut live = start(port);
        live.reported();
        drop(held);
        freed(&live, port);
        let first = live.admitted();
        if first != Err(FrameFault::Cut) {
            return (live, port, first);
        }
        live.refused(UNBOUND);
        let bound = TcpListener::bind(("127.0.0.1", port)).map(drop);
        let bound = bound.map_err(|error| error.kind());
        let taken = Err(io::ErrorKind::AddrInUse);
        assert_eq!(bound, taken, "{UNBOUND}, and port {port} is not in use");
    }
    panic!("{UNBOUND}: each of the ports {past:?} was in use");
}

#[test]
fn the_named_port_remains_available_with_a_full_ephemeral_range() {
    let held = reserve_port(1024..=u16::MAX, &[]);
    assert_ne!(held.local_addr().expect("the held address").port(), 0);
}

#[test]
fn a_live_link_reports_its_names_and_runs_its_session_behind_one_empty_answer() {
    within(|| {
        for named in [true, false] {
            let post = Act::Post {
                body: "one".into(),
                answer: "1".into(),
            };
            let end = Act::End("end_turn".into());
            let acts = [post, Act::Result(DOCUMENT.into()), end];
            let program = agent::words("agent", Path::new("/dev/null"), &acts);
            let start = |port| Live::new("live-session", port, program.clone());
            let (mut live, port, call) = if named {
                let start = |port| start(Some(port));
                let (live, port, call) = on_a_named_port(start, |_, _| ());
                (live, Some(port), call)
            } else {
                let mut live = start(None);
                live.reported();
                let call = live.admitted();
                (live, None, call)
            };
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

fn limited(port: u16) -> Live {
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
    Live::of(case, link)
}

fn shaped_on_its_named_port(freed: impl FnMut(&Live, u16)) {
    let (mut live, port, call) = on_a_named_port(limited, freed);
    let shaped = br#"{"max_tokens":2000,"anthropic_version":"bedrock-2023-05-31"}"#;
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
}

#[test]
fn a_live_link_on_its_named_port_shapes_a_call_by_its_limit_word() {
    within(|| shaped_on_its_named_port(|_, _| ()));
}

fn red(case: impl FnOnce()) -> String {
    let ended = panic::catch_unwind(AssertUnwindSafe(case)).expect_err("the case is red");
    *ended.downcast().expect("the words of a red case")
}

fn shaped_behind_takes(takes: usize, starts: &mut usize) {
    let mut taken = Vec::new();
    shaped_on_its_named_port(|_, port| {
        *starts += 1;
        if *starts <= takes {
            taken.extend(TcpListener::bind(("127.0.0.1", port)));
        }
    });
}

#[test]
fn a_taken_port_costs_one_start_of_five_and_every_other_end_is_red_at_once() {
    within(|| {
        let mut starts = 0;
        shaped_behind_takes(1, &mut starts);
        assert!(starts > 1, "a start behind the taken port");
        starts = 0;
        let words = red(|| shaped_behind_takes(PORTS, &mut starts));
        assert!(words.starts_with(&format!("{UNBOUND}: each")), "{words}");
        assert_eq!(starts, PORTS, "the starts of the red case");
        let mut roots = Vec::new();
        let words = red(|| {
            shaped_on_its_named_port(|live, _| {
                roots.push(live.case.root().to_path_buf());
                fs::remove_file(prompt(&live.case)).expect("the prompt is removed");
            });
        });
        assert!(words.contains("the prompt did not read"), "{words}");
        assert_eq!(roots.len(), 1, "the starts of the red case");
        fs::remove_dir_all(&roots[0]).expect("the red case's directory is removed");
        let held = held_port(&[]);
        let other = held.local_addr().expect("the held port").port();
        let words = red(|| drop(on_a_named_port(|_| limited(other), |_, _| ())));
        assert!(words.contains("is not in use"), "{words}");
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
        live.refused(UNBOUND);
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
fn a_run_directory_is_bare_where_it_lists_and_holds_user_alone() {
    let case = Case::new("live-run");
    let run = case.root();
    let made = |name: &str| fs::create_dir(run.join(name)).map(|()| names::bare(run));
    assert!(made("user").is_ok_and(|bare| bare), "the covers' own name");
    assert!(made("systemd").is_ok_and(|bare| !bare), "another name");
    assert!(!names::bare(&run.join("none")), "one that does not list");
    case.finish();
}

#[test]
fn a_live_link_says_that_keys_are_absent_where_no_such_call_exists_and_not_behind_a_refusal() {
    within(|| {
        for (errno, word) in [(libc::ENOSYS, "absent"), (libc::EPERM, "open")] {
            let case = Case::new("live-keys");
            let mut link = placed(&case);
            link.args(agent::pairs()).arg("--").args(refusal_probe());
            refuse(&mut link, libc::SYS_keyctl as u32, errno as u32);
            let mut live = Live::of(case, link);
            let names = read_names(&mut live.frames).expect("the link's first frame");
            let names = String::from_utf8_lossy(&names);
            assert!(names.contains(&format!("\nkeys:{word}\n")), "{names:?}");
            live.refused(UNADMITTED);
        }
    });
}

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
        let names = String::from_utf8(names).expect("seven lines");
        let lines: Vec<&str> = names.lines().collect();
        assert_eq!(lines.len(), 7, "{names:?}");
        assert_eq!(lines[4..].join("\n") + "\n", root(), "the other three");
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
