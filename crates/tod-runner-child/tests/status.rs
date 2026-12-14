//! The cases of `src/status.rs` over real children. `main` dispatches each role on its process's first thread.

#[path = "support/peer.rs"]
mod peer;
#[path = "../src/status.rs"]
mod status;

use std::io::{self, Read};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::Duration;

use peer::identity::Identity;
use peer::{IDLE_BOUND, PACE, Part};
use status::{Exit, State};

const EXIT_CODE: i32 = 7;
const ROLE_LIFE: Duration = Duration::from_secs(30);
const GRACE_PACES: u32 = 200;
const ECHILD: i32 = 10;
const SILENT: &str = "the_cases_write_nothing_on_standard_output";
const EXITS: &str = "a_child_that_exits_by_itself_reads_as_exited_and_stays_waitable";
const IDLES: &str = "a_child_that_idles_through_a_grace_reads_as_running";
const SKIP: &str = "--skip=";

type Case = (&'static str, fn());

const CASES: [Case; 10] = [
    (
        "two_filters_select_each_case_that_matches_either",
        two_filters_select_each_case_that_matches_either,
    ),
    (
        "a_report_reads_as_an_exit_by_its_code_alone",
        a_report_reads_as_an_exit_by_its_code_alone,
    ),
    (
        EXITS,
        a_child_that_exits_by_itself_reads_as_exited_and_stays_waitable,
    ),
    (IDLES, a_child_that_idles_through_a_grace_reads_as_running),
    (
        "a_traced_child_stopped_by_sigstop_reads_as_another_report",
        a_traced_child_stopped_by_sigstop_reads_as_another_report,
    ),
    (
        "a_leader_that_ended_reads_as_running_while_a_thread_runs_on",
        a_leader_that_ended_reads_as_running_while_a_thread_runs_on,
    ),
    (
        "the_collecting_wait_takes_an_exit_and_frees_the_id",
        the_collecting_wait_takes_an_exit_and_frees_the_id,
    ),
    (
        "the_collecting_wait_takes_no_status_from_a_process_that_runs",
        the_collecting_wait_takes_no_status_from_a_process_that_runs,
    ),
    (
        "the_collecting_wait_takes_a_traced_stop_and_leaves_the_process_signalable",
        the_collecting_wait_takes_a_traced_stop_and_leaves_the_process_signalable,
    ),
    (SILENT, || peer::silent(SILENT)),
];

fn roles(role: &str, _seed: u64) -> Part {
    match role {
        "exit" => Part::Host(Box::new(|| std::process::exit(EXIT_CODE))),
        "idle" => Part::Host(Box::new(|| thread::sleep(ROLE_LIFE))),
        "traced" => Part::Host(Box::new(|| {
            peer::trace_me();
            println!("traced");
            thread::sleep(ROLE_LIFE);
        })),
        "leader-ends" => Part::Host(Box::new(|| {
            thread::spawn(|| {
                let _ = io::stdin().read(&mut [0]);
                std::process::exit(EXIT_CODE);
            });
            peer::end_thread();
        })),
        other => panic!("no role is named {other}"),
    }
}

/// `main` implements harness-style discovery and selection: `--list` prints each matching case as `<name>: test`,
/// and `--exact` matches the full case name.
fn main() {
    peer::play(roles);
    let (list, chosen) = chosen(std::env::args().skip(1));
    let mut failed = false;
    for (name, case) in chosen {
        if list {
            println!("{name}: test");
        } else if std::panic::catch_unwind(case).is_err() {
            eprintln!("test {name} ... FAILED");
            failed = true;
        }
    }
    if failed {
        std::process::exit(101);
    }
}

/// `chosen` returns the parsed `--list` flag and the selected entries in `CASES` order. A parsed `--ignored`
/// selects zero cases. Otherwise, selection starts with all cases, positional filters retain their combined
/// matches, and `--skip` filters remove theirs.
fn chosen(mut args: impl Iterator<Item = String>) -> (bool, Vec<Case>) {
    let (mut list, mut exact, mut ignored) = (false, false, false);
    let (mut named, mut skipped) = (Vec::new(), Vec::new());
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--list" => list = true,
            "--exact" => exact = true,
            "--ignored" => ignored = true,
            "--skip" => skipped.extend(args.next()),
            "--" => named.extend(args.by_ref()),
            skip if skip.starts_with(SKIP) => skipped.push(skip[SKIP.len()..].to_owned()),
            "--format" | "--test-threads" | "--color" | "--logfile" | "--shuffle-seed" | "-Z" => {
                drop(args.next());
            }
            flag if flag.len() > 1 && flag.starts_with('-') => (),
            _ => named.push(arg),
        }
    }
    let hit = |filter: &String, case: &str| {
        if exact {
            case == filter
        } else {
            case.contains(filter.as_str())
        }
    };
    let chosen = |case: &str| {
        !ignored
            && (named.is_empty() || named.iter().any(|filter| hit(filter, case)))
            && !skipped.iter().any(|filter| hit(filter, case))
    };
    let cases = CASES.into_iter().filter(|(name, _)| chosen(name)).collect();
    (list, cases)
}

struct Kept(Option<Child>, Identity);

impl Kept {
    fn child(&mut self) -> &mut Child {
        self.0.as_mut().expect("the case holds its child")
    }

    fn own(&self) -> Identity {
        self.1
    }

    fn released(mut self) -> Child {
        self.0.take().expect("the case holds its child")
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn start(role: &str) -> Kept {
    let child = Command::new(std::env::current_exe().expect("the test binary's path"))
        .env(peer::ROLE, role)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the role starts");
    let own = Identity::of(child.id());
    Kept(Some(child), own)
}

fn read(pid: u32) -> io::Result<State> {
    peer::guarded("the status read", move || status::read(pid))
}

fn collect(pid: u32) -> io::Result<Option<ExitStatus>> {
    peer::guarded("the collecting wait", move || status::collect(pid))
        .map(|taken| taken.map(ExitStatus::from_raw))
}

fn no_such_child(result: &io::Result<Option<ExitStatus>>) -> bool {
    matches!(result, Err(error) if error.raw_os_error() == Some(ECHILD))
}

fn names(args: &[&str]) -> (bool, Vec<&'static str>) {
    let (list, cases) = chosen(args.iter().map(|arg| (*arg).to_owned()));
    (list, cases.into_iter().map(|(name, _)| name).collect())
}

fn two_filters_select_each_case_that_matches_either() {
    let all: Vec<&str> = CASES.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        names(&[]),
        (false, all.clone()),
        "with no filter a run takes every case"
    );
    let valued = [
        ["--format", "terse"],
        ["--test-threads", "1"],
        ["--color", "never"],
        ["--logfile", "log"],
        ["--shuffle-seed", "7"],
        ["-Z", "unstable-options"],
    ];
    for option in valued {
        assert_eq!(
            names(&[option.as_slice(), &["--list"]].concat()),
            (true, all.clone()),
            "the value of {} is no filter, so a list holds every case",
            option[0]
        );
    }
    for flag in [&[][..], &["--list"]] {
        let list = !flag.is_empty();
        let chosen = |filters: &[&str]| names(&[flag, filters].concat());
        assert_eq!(
            chosen(&["idles", "exits_by_itself"]),
            (list, vec![EXITS, IDLES]),
            "two filters select each case that matches either, in the cases' order, for a list ({list}) and a run alike"
        );
        assert_eq!(
            chosen(&["--exact", IDLES, EXITS]),
            (list, vec![EXITS, IDLES]),
            "two whole names under --exact select both cases"
        );
        assert_eq!(
            chosen(&["--exact", "idles", EXITS]),
            (list, vec![EXITS]),
            "--exact holds each filter to a whole name"
        );
        assert_eq!(
            chosen(&["a_child", "child_that_idles"]),
            (list, vec![EXITS, IDLES]),
            "a case that two filters match is selected once"
        );
        assert_eq!(
            chosen(&["a_child", "--skip", "idles"]),
            (list, vec![EXITS]),
            "a --skip filter takes out a case that a positional filter matches"
        );
        assert_eq!(
            chosen(&["a_child", "--skip=idles"]),
            (list, vec![EXITS]),
            "--skip=FILTER takes out the cases that --skip FILTER takes out"
        );
        assert_eq!(
            chosen(&["--skip=idles", "--skip=exits_by_itself", "a_child"]),
            (list, Vec::new()),
            "each --skip=FILTER takes out its own cases"
        );
        assert_eq!(
            chosen(&["exits_by_itself", "--", "idles", "--skip", "idles"]),
            (list, vec![EXITS, IDLES]),
            "each token behind -- is a positional filter, a later --skip and the token behind it among them"
        );
        assert_eq!(
            chosen(&["--", "--exact", "idles"]),
            (list, vec![IDLES]),
            "--exact behind -- is a filter that matches no case and holds no filter to a whole name"
        );
        assert_eq!(
            chosen(&["--", "--format", "idles"]),
            (list, vec![IDLES]),
            "behind -- the token that follows an option with a value is a positional filter"
        );
        assert_eq!(
            chosen(&["a_child", "--", "--skip=idles"]),
            (list, vec![EXITS, IDLES]),
            "--skip=FILTER behind -- is a positional filter and takes out no case"
        );
        assert_eq!(
            chosen(&["a_child", "--ignored"]),
            (list, Vec::new()),
            "--ignored selects no case, since the binary holds no ignored case"
        );
    }
    assert_eq!(
        names(&["--", "--list"]),
        (false, Vec::new()),
        "--list behind -- is a filter that matches no case, so the call is a run of no case"
    );
    for (args, list) in [(&["-"][..], false), (&["--list", "-"], true)] {
        assert_eq!(
            names(args),
            (list, Vec::new()),
            "a lone - is a positional filter, which matches no case, so a list ({list}) and a run alike select no name"
        );
    }
    let mut list = Command::new(std::env::current_exe().expect("the test binary's path"));
    list.args(["--list", "--format", "terse", "--exact", IDLES, EXITS]);
    let listed = peer::silence::bounded(&mut list, peer::silence::LIFE)
        .unwrap_or_else(|_| panic!("the test binary lists its cases"));
    assert!(
        listed.status.success(),
        "the list under two filters ends with status 0: {}",
        listed.status
    );
    assert_eq!(
        String::from_utf8(listed.stdout).as_deref(),
        Ok(format!("{EXITS}: test\n{IDLES}: test\n").as_str()),
        "the binary itself lists both cases that its two filters name"
    );
}

fn a_report_reads_as_an_exit_by_its_code_alone() {
    let exits = [
        (libc::CLD_EXITED, Exit::Code),
        (libc::CLD_KILLED, Exit::Killed),
        (libc::CLD_DUMPED, Exit::Dumped),
    ];
    for (code, exit) in exits {
        assert_eq!(
            status::state_of(libc::SIGCHLD, code),
            State::Exited(exit),
            "a report of the code {code} reads as the exit {exit:?}"
        );
    }
    let others = [
        libc::CLD_TRAPPED,
        libc::CLD_STOPPED,
        libc::CLD_CONTINUED,
        0,
        libc::CLD_CONTINUED + 1,
        -1,
    ];
    for code in others {
        assert_eq!(
            status::state_of(libc::SIGCHLD, code),
            State::Other,
            "a report of the code {code}, which names no exit, reads as another report than an exit"
        );
    }
    for code in exits.iter().map(|(code, _)| *code).chain(others) {
        assert_eq!(
            status::state_of(0, code),
            State::Running,
            "a call that filled no report, signal 0, reads as running whatever its code field holds ({code})"
        );
    }
}

#[track_caller]
fn exit_of(pid: u32) -> Exit {
    for _ in 0..IDLE_BOUND {
        if let State::Exited(exit) = read(pid).expect("the status read of a child succeeds") {
            return exit;
        }
        thread::sleep(PACE);
    }
    panic!("{pid} exits in {IDLE_BOUND} paces");
}

#[track_caller]
fn collected(kept: Kept) -> ExitStatus {
    let own = kept.own();
    let mut child = kept.released();
    let status =
        peer::guarded("the wait", move || child.wait()).expect("the wait collects the child");
    assert!(
        matches!(read(own.pid()), Err(error) if error.raw_os_error() == Some(ECHILD)),
        "a read of a collected child returns the call's error, ECHILD"
    );
    assert!(
        own.gone(),
        "the wait takes the child out of the process table"
    );
    status
}

fn a_child_that_exits_by_itself_reads_as_exited_and_stays_waitable() {
    let mut kept = start("exit");
    let pid = kept.child().id();
    assert_eq!(
        exit_of(pid),
        Exit::Code,
        "a child that calls exit reads as exited by its own code"
    );
    assert_eq!(
        read(pid).ok(),
        Some(State::Exited(Exit::Code)),
        "a second read reports the same exit: the first read left the child waitable"
    );
    let status = collected(kept);
    assert_eq!(
        (status.code(), status.signal()),
        (Some(EXIT_CODE), None),
        "the wait behind the two reads collects the child's own exit code"
    );
}

fn a_child_that_idles_through_a_grace_reads_as_running() {
    let mut kept = start("idle");
    let pid = kept.child().id();
    for _ in 0..GRACE_PACES {
        assert_eq!(
            read(pid).ok(),
            Some(State::Running),
            "each of {GRACE_PACES} paced reads of a child that idles reports it as running"
        );
        thread::sleep(PACE);
    }
    kept.child().kill().expect("the case kills the idle child");
    assert_eq!(exit_of(pid), Exit::Killed, "a killed child reads as killed");
    assert_eq!(
        collected(kept).signal(),
        Some(9),
        "the wait behind the reads collects the kill's signal"
    );
}

fn a_traced_child_stopped_by_sigstop_reads_as_another_report() {
    let mut kept = start("traced");
    let pid = kept.child().id();
    let mut output = kept
        .child()
        .stdout
        .take()
        .expect("the role's output is piped");
    let traced = peer::guarded("the read of the role's line", move || {
        let mut line = [0; 7];
        output.read_exact(&mut line).map(|()| line)
    });
    assert_eq!(
        traced.expect("the role's output reads").as_slice(),
        b"traced\n",
        "the role made this process its tracer"
    );
    let stop = peer::guarded("the stop signal's shell", move || {
        Command::new("/bin/sh")
            .args(["-c", "kill -STOP \"$1\"", "sh", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()
    });
    assert!(
        stop.expect("the shell starts").success(),
        "the shell sends SIGSTOP to the traced child"
    );
    peer::await_tracing_stop(pid);
    for _ in 0..GRACE_PACES {
        assert_eq!(
            read(pid).ok(),
            Some(State::Other),
            "each read of a traced child that SIGSTOP stopped reports another event than an exit"
        );
    }
    kept.child()
        .kill()
        .expect("the case kills the stopped child");
    assert_eq!(
        exit_of(pid),
        Exit::Killed,
        "the kill ends the child that the reads left signalable"
    );
    assert_eq!(
        collected(kept).signal(),
        Some(9),
        "the wait behind the reads collects the kill's signal"
    );
}

fn a_leader_that_ended_reads_as_running_while_a_thread_runs_on() {
    let mut kept = start("leader-ends");
    let pid = kept.child().id();
    let mut paces = 0;
    while !matches!(peer::stat(pid), Some(('Z', _, _))) {
        paces += 1;
        assert!(
            paces < IDLE_BOUND,
            "the entry of a process whose first thread ended reads Z"
        );
        thread::sleep(PACE);
    }
    for _ in 0..GRACE_PACES {
        assert_eq!(
            read(pid).ok(),
            Some(State::Running),
            "each of {GRACE_PACES} paced reads reports as running a child whose first thread ended while another thread runs on, though its entry reads Z"
        );
        thread::sleep(PACE);
    }
    drop(kept.child().stdin.take());
    assert_eq!(
        exit_of(pid),
        Exit::Code,
        "the child reads as exited once its last thread exits the process"
    );
    let status = collected(kept);
    assert_eq!(
        (status.code(), status.signal()),
        (Some(EXIT_CODE), None),
        "the wait collects the code that the last thread exited with"
    );
}

fn the_collecting_wait_takes_an_exit_and_frees_the_id() {
    let kept = start("exit");
    let own = kept.own();
    let child = kept.released();
    let pid = child.id();
    assert_eq!(exit_of(pid), Exit::Code, "the role exits by its own code");
    let taken = collect(pid).expect("the collecting wait of an exited child succeeds");
    assert_eq!(
        taken.map(|exit| (exit.code(), exit.signal())),
        Some((Some(EXIT_CODE), None)),
        "the collecting wait takes the exit of a child that exited by itself, with its code"
    );
    assert!(
        own.gone(),
        "the collecting wait takes the child out of the process table"
    );
    assert!(
        no_such_child(&collect(pid)),
        "a second collecting wait finds no child under the id, ECHILD"
    );
    assert!(
        matches!(read(pid), Err(error) if error.raw_os_error() == Some(ECHILD)),
        "a read of the collected child's state returns ECHILD"
    );
    drop(child);

    let mut kept = start("leader-ends");
    let own = kept.own();
    let pid = kept.child().id();
    let mut paces = 0;
    while !matches!(peer::stat(pid), Some(('Z', _, _))) {
        paces += 1;
        assert!(
            paces < IDLE_BOUND,
            "the entry of a process whose first thread ended reads Z"
        );
        thread::sleep(PACE);
    }
    for _ in 0..GRACE_PACES {
        assert_eq!(
            collect(pid).ok(),
            Some(None),
            "each of {GRACE_PACES} collecting waits takes no status from a child whose first thread ended while another thread runs on"
        );
    }
    drop(kept.child().stdin.take());
    assert_eq!(
        exit_of(pid),
        Exit::Code,
        "the child reads as exited once its last thread exits the process"
    );
    let child = kept.released();
    let taken = collect(pid).expect("the collecting wait of an exited child succeeds");
    assert_eq!(
        taken.map(|exit| (exit.code(), exit.signal())),
        Some((Some(EXIT_CODE), None)),
        "the collecting wait takes the code that the last thread exited with"
    );
    assert!(
        own.gone() && no_such_child(&collect(pid)),
        "the collecting wait frees the id"
    );
    drop(child);
}

fn the_collecting_wait_takes_no_status_from_a_process_that_runs() {
    let mut kept = start("idle");
    let own = kept.own();
    let pid = kept.child().id();
    for _ in 0..GRACE_PACES {
        assert_eq!(
            collect(pid).ok(),
            Some(None),
            "each of {GRACE_PACES} paced collecting waits takes no status from a child that idles"
        );
        thread::sleep(PACE);
    }
    let above = u32::try_from(libc::pid_t::MAX).expect("the largest pid_t is positive") + 1;
    for id in [0, above, u32::MAX] {
        let refused = collect(id);
        assert!(
            matches!(&refused, Err(error) if error.kind() == io::ErrorKind::InvalidInput),
            "the id {id}, which is no positive pid_t, returns InvalidInput: {refused:?}"
        );
    }
    assert_eq!(
        read(pid).ok(),
        Some(State::Running),
        "the child runs on behind the collecting waits"
    );
    kept.child().kill().expect("the case kills the idle child");
    assert_eq!(exit_of(pid), Exit::Killed, "a killed child reads as killed");
    let child = kept.released();
    let taken = collect(pid).expect("the collecting wait of a killed child succeeds");
    assert_eq!(
        taken.map(|exit| (exit.code(), exit.signal())),
        Some((None, Some(9))),
        "the collecting wait takes the kill's signal"
    );
    assert!(
        own.gone() && no_such_child(&collect(pid)),
        "the collecting wait frees the id"
    );
    drop(child);
}

fn the_collecting_wait_takes_a_traced_stop_and_leaves_the_process_signalable() {
    let mut kept = start("traced");
    let pid = kept.child().id();
    let mut output = kept
        .child()
        .stdout
        .take()
        .expect("the role's output is piped");
    let traced = peer::guarded("the read of the role's line", move || {
        let mut line = [0; 7];
        output.read_exact(&mut line).map(|()| line)
    });
    assert_eq!(
        traced.expect("the role's output reads").as_slice(),
        b"traced\n",
        "the role made this process its tracer"
    );
    let stop = peer::guarded("the stop signal's shell", move || {
        Command::new("/bin/sh")
            .args(["-c", "kill -STOP \"$1\"", "sh", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()
    });
    assert!(
        stop.expect("the shell starts").success(),
        "the shell sends SIGSTOP to the traced child"
    );
    peer::await_tracing_stop(pid);
    let taken = collect(pid).expect("the collecting wait of a stopped child succeeds");
    assert_eq!(
        taken.map(|stop| (stop.code(), stop.signal(), stop.stopped_signal())),
        Some((None, None, Some(libc::SIGSTOP))),
        "the collecting wait takes the traced child's stop, a status with no exit code and no terminating signal"
    );
    assert!(
        matches!(peer::stat(pid), Some(('t', _, _))),
        "the child stands in its tracing stop behind the collecting wait"
    );
    assert_eq!(
        collect(pid).ok(),
        Some(None),
        "a second collecting wait takes no status: the child reports its stop once"
    );
    kept.child()
        .kill()
        .expect("the case kills the stopped child");
    assert_eq!(
        exit_of(pid),
        Exit::Killed,
        "the kill ends the child: the collecting wait left the handle of the standard library with no status, so its kill sends the signal"
    );
    assert_eq!(
        collected(kept).signal(),
        Some(9),
        "the wait of the standard library collects the kill's signal"
    );
}
