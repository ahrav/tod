#[path = "support/peer.rs"]
mod peer;

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::Record;
use tod_core::ports::runner::{PeerMove, RunEnd, RunPoll, ScriptedPeer, Submitted};
use tod_core::records::{CompartmentId, SchemaVersion, ScopeId, Serves, Task, Timestamp};
use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply, RunRequest};
use tod_runner_child::Launch;

use peer::{GRACE, Host, IDLE_BOUND, PACE, Part, Peer, ZOMBIE_PACES, run_id};

const CASE: &str = "a_failed_start_leaves_the_id_free";
const HELPER_LIFE: Duration = Duration::from_secs(30);
const REFUSAL_GRACE: Duration = Duration::from_secs(2);

struct Ends(PeerMove);

impl ScriptedPeer for Ends {
    fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
        self.0.clone()
    }
}

fn own(play: fn(&mut Peer)) -> Part {
    Part::Peer(Box::new(play))
}

fn roles(role: &str, _seed: u64) -> Part {
    match role {
        "exit" => Part::script(Ends(PeerMove::Exit)),
        "hang" => Part::script(Ends(PeerMove::Hang)),
        "report-then-exit" => own(|peer| {
            peer.report();
            peer.checked();
        }),
        "report-then-ask" => own(|peer| {
            peer.report();
            peer.send(&RunRequest::ModelCall(Vec::new()));
            peer.drain();
        }),
        "report-then-stall" => own(|peer| {
            peer.send(&peer.report_request());
            peer.stall();
        }),
        "tidy" => own(tidy),
        "sleep" => Part::Host(Box::new(|| std::thread::sleep(HELPER_LIFE))),
        "linger" => own(|peer| {
            peer.report();
            peer.checked();
            peer.drain();
            peer.stall();
        }),
        "traced" => own(|peer| {
            peer.report();
            peer::stop_traced();
        }),
        "traced-at-end" => own(|peer| {
            peer.report();
            peer.drain();
            peer::stop_traced();
        }),
        other => panic!("no role is named {other}"),
    }
}

/// The peer holds a helper process, names the helper's id in request 2, sends request 3 once it read reply 2, and
/// 20 paced sleeps behind its input's end, a tenth of the cases' grace, kills and collects the helper before it
/// exits, so a kill sent at the close reaches the peer first. The helper closes the peer's descriptor 3 and ends by
/// itself after 30 seconds.
fn tidy(peer: &mut Peer) {
    peer.report();
    let mut helper = Command::new("/bin/sh")
        .arg("-c")
        .arg("exec \"$0\" \"$@\" 3>&-")
        .arg(std::env::current_exe().expect("the test binary's path"))
        .arg(CASE)
        .args(peer::FLAGS)
        .env(peer::ROLE, "sleep")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the peer's helper starts");
    peer.send(&RunRequest::ModelCall(helper.id().to_le_bytes().to_vec()));
    let reply = peer.reply();
    if reply == Some(RunReply::Stepped) {
        peer.send(&RunRequest::ModelCall(Vec::new()));
        peer.drain();
        for _ in 0..20 {
            std::thread::sleep(PACE);
        }
    }
    helper.kill().expect("the peer kills its helper");
    helper.wait().expect("the peer collects its helper");
    assert_eq!(reply, Some(RunReply::Stepped), "reply to tidy request 2");
}

fn refused<T: std::fmt::Debug>(result: &Result<T, tod_core::port_error::PortError>) -> bool {
    matches!(result, Err(error) if error.kind() == PortErrorKind::Refused)
}

#[test]
fn a_failed_start_leaves_the_id_free() {
    peer::play(roles);
    let _alone = peer::alone();
    let host = Host::new(
        Launch::new("/nonexistent/tod-runner-child-program")
            .arg("argword")
            .env("ENVNAME", "envword")
            .grace(GRACE)
            .expect("the case's grace is inside the bound"),
    );
    let run = run_id(1);
    let failed = host.submit(run);
    assert!(
        matches!(&failed, Err(error) if error.kind() == PortErrorKind::Unavailable),
        "a start whose program names no file is Unavailable: {failed:?}"
    );
    assert!(
        matches!(&failed, Err(error) if error.detail().ends_with("(os error 2)")
            && ["nonexistent", "argword", "ENVNAME", "envword"]
                .iter()
                .all(|word| !error.detail().contains(word))),
        "the error's detail holds the system's error number and no path, argument or pair: {failed:?}"
    );
    assert!(refused(&host.poll(run)), "the id stays free");
    let form = format!("{:?}", host.0);
    assert!(
        form.contains("runs: 0")
            && ["nonexistent", "argword", "ENVNAME", "envword"]
                .iter()
                .all(|word| !form.contains(word)),
        "the adapter's debug form holds its count of runs and no path, argument or pair: {form}"
    );
    for name in ["", "NAME=word"] {
        host.0
            .set_launch(peer::launch(CASE, "hang", 0, GRACE).env(name, "envword"));
        let failed = host.submit(run);
        assert!(
            matches!(&failed, Err(error) if error.kind() == PortErrorKind::Unavailable
                && !error.detail().contains("envword")
                && (name.is_empty() || !error.detail().contains(name))),
            "a start with the environment name {name:?} is Unavailable: {failed:?}"
        );
        assert_eq!(
            peer::children(),
            Vec::new(),
            "the refused start starts no child"
        );
        assert!(refused(&host.poll(run)), "the id stays free");
    }
    host.0.set_launch(peer::launch(CASE, "hang", 0, GRACE));
    assert_eq!(host.submit(run), Ok(Submitted::New), "the free id is new");
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Idle),
        "the hanging peer's run is live"
    );
    assert_eq!(host.stop(run), Ok(()), "stop on a live run is Ok");
    assert_eq!(peer::children(), Vec::new(), "the stop reaps the child");
    host.0.set_launch(peer::launch(CASE, "exit", 0, GRACE));
    let exits = run_id(2);
    assert_eq!(host.submit(exits), Ok(Submitted::New), "a fresh id is new");
    assert_eq!(
        host.awaited(exits),
        RunPoll::Ended(RunEnd::Exited),
        "a peer that exits ends its run as Exited"
    );
    assert_eq!(
        peer::children(),
        Vec::new(),
        "the poll that observes the exit reaps the child, with no stop"
    );
    ends_reap_their_child(&host);
    assert_eq!(peer::children(), Vec::new(), "every end reaps its child");
    stop_holds_the_whole_grace(&host);
    assert_eq!(peer::children(), Vec::new(), "the kill reaps the child");
    stop_lets_a_peer_exit_at_its_inputs_end(&host);
    assert_eq!(peer::children(), Vec::new(), "the stop reaps the child");
    a_refusing_answer_waits_the_grace(&host);
    assert_eq!(peer::children(), Vec::new(), "the refusal reaps the child");
    a_duplicate_starts_no_process(&host);
    stop_ends_a_traced_peer(&host);
    assert_eq!(
        peer::children(),
        Vec::new(),
        "the stop reaps the traced child"
    );
    the_drop_ends_a_traced_peer();
    assert_eq!(
        peer::children(),
        Vec::new(),
        "the drop reaps the traced child"
    );
    stop_ends_a_peer_that_replaces_its_image_inside_the_grace(&host);
    assert_eq!(
        peer::children(),
        Vec::new(),
        "the stop reaps the child that replaced its image"
    );
    an_exit_ahead_of_the_tracing_stop_names_the_trace_requirement(&host);
    assert_eq!(
        peer::children(),
        Vec::new(),
        "the stop reaps the exited child"
    );
}

fn an_exit_ahead_of_the_tracing_stop_names_the_trace_requirement(host: &Host) {
    host.0
        .set_launch(peer::launch(CASE, "report-then-exit", 0, GRACE));
    let run = run_id(13);
    let pid = host.started(run).pid;
    let start = Instant::now();
    let failed = std::panic::catch_unwind(move || peer::await_tracing_stop(pid))
        .expect_err("the wait for a tracing stop of a peer that exits fails");
    let waited = start.elapsed();
    let message = failed
        .downcast_ref::<String>()
        .expect("the wait's failure holds its message");
    assert!(
        message.contains("exited ahead of a tracing stop") && message.contains("PTRACE_TRACEME"),
        "the failure names the peer's exit and the trace requirement: {message}"
    );
    assert!(
        waited >= PACE * ZOMBIE_PACES,
        "the wait holds the exited peer's Z for {ZOMBIE_PACES} paces before it fails: it failed after {waited:?}"
    );
    host.checked(run, 2);
    assert_eq!(
        host.stop(run),
        Ok(()),
        "stop on the exited peer's run is Ok"
    );
    assert!(peer::gone(pid), "the stop reaps the exited peer");
}

/// The peer made the adapter its tracer and stands in a tracing stop, which the adapter's status wait would
/// report as the child's status. `stop` kills the peer at the grace's end and collects it.
fn stop_ends_a_traced_peer(host: &Host) {
    host.0.set_launch(peer::launch(CASE, "traced", 0, GRACE));
    let run = run_id(11);
    let report = host.started(run);
    peer::await_tracing_stop(report.pid);
    assert_eq!(
        host.stop(run),
        Ok(()),
        "stop on a peer that stands in a tracing stop is Ok: the kill at the grace's end reaps it"
    );
    assert!(
        peer::gone(report.pid),
        "the traced peer's id is gone from /proc behind the stop"
    );
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Ended(RunEnd::Stopped)),
        "the run ends as Stopped"
    );
}

fn stop_ends_a_peer_that_replaces_its_image_inside_the_grace(host: &Host) {
    host.0
        .set_launch(peer::launch(CASE, "traced-at-end", 0, GRACE));
    let run = run_id(14);
    let pid = host.started(run).pid;
    let watch = std::thread::spawn(move || {
        for _ in 0..IDLE_BOUND {
            match peer::stat(pid) {
                Some(('t', _, _)) => return true,
                None if peer::gone(pid) => return false,
                _ => std::thread::sleep(PACE),
            }
        }
        false
    });
    assert_eq!(
        host.stop(run),
        Ok(()),
        "stop on a traced peer whose image a thread other than its leader replaces at its input's end is Ok: the kill at the grace's end reaps it"
    );
    assert!(
        peer::gone(pid),
        "the peer's id is gone from the process table behind the stop"
    );
    assert!(
        watch.join().expect("the watch of the peer's entry returns"),
        "the peer stood in a tracing stop before its id was gone, so its replacement fell inside the stop's grace"
    );
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Ended(RunEnd::Stopped)),
        "the run ends as Stopped"
    );
}

fn the_drop_ends_a_traced_peer() {
    let host = Host::new(peer::launch(CASE, "traced", 0, GRACE));
    let report = host.started(run_id(12));
    peer::await_tracing_stop(report.pid);
    peer::guarded("the drop", move || drop(host));
    assert!(
        peer::gone(report.pid),
        "the traced peer's id is gone from /proc behind the drop"
    );
}

fn census() -> Vec<u32> {
    peer::children().into_iter().map(|(pid, _)| pid).collect()
}

fn a_duplicate_starts_no_process(host: &Host) {
    host.0
        .set_launch(peer::launch(CASE, "report-then-ask", 0, GRACE));
    let run = run_id(9);
    let report = host.started(run);
    let asked = host.awaited(run);
    assert!(
        matches!(asked, RunPoll::Asked { seq: 2, .. }),
        "request 2 is outstanding"
    );
    let collected = peer::waited_child_minor_faults();
    assert_eq!(
        census(),
        vec![report.pid],
        "the run's peer is the host's one child before the repeated submit, zombies counted"
    );
    assert_eq!(
        host.submit(run),
        Ok(Submitted::Duplicate),
        "a repeated submit of an outstanding run is Duplicate"
    );
    assert_eq!(
        census(),
        vec![report.pid],
        "the duplicate starts no process: the run's peer stays the host's one child, zombies counted"
    );
    assert_eq!(
        peer::waited_child_minor_faults(),
        collected,
        "the duplicate starts no process that the host collects ahead of the census: the page faults of the host's collected children stand as before the repeated submit"
    );
    assert_eq!(
        host.poll(run),
        Ok(asked),
        "request 2 stays outstanding behind the duplicate"
    );
    assert_eq!(host.stop(run), Ok(()), "stop on the run is Ok");
    assert_eq!(
        census(),
        Vec::new(),
        "the stop of the run leaves no child of the host, zombies counted"
    );
}

/// The answer that first observes an end, the answer that refuses a reply and the poll behind a failed write each
/// reap the child.
fn ends_reap_their_child(host: &Host) {
    host.0
        .set_launch(peer::launch(CASE, "report-then-exit", 0, GRACE));
    let run = run_id(3);
    let report = host.started(run);
    host.checked(run, 2);
    let mut answered = host.answer(run, 1, RunReply::Stepped);
    for _ in 0..IDLE_BOUND {
        if answered.is_err() {
            break;
        }
        std::thread::sleep(PACE);
        answered = host.answer(run, 1, RunReply::Stepped);
    }
    assert!(
        refused(&answered),
        "a repeat of answer 1 is Refused once the peer's exit ends the run: {answered:?}"
    );
    assert!(
        peer::gone(report.pid),
        "the answer that first observes the end reaps the child"
    );
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Ended(RunEnd::Exited)),
        "the peer's own exit behind its checks ends the run as Exited"
    );

    let rest = peer::Rest::new();
    host.0
        .set_launch(rest.named(peer::launch(CASE, "report-then-ask", 0, REFUSAL_GRACE)));
    let run = run_id(4);
    let report = host.started(run);
    assert!(
        matches!(host.awaited(run), RunPoll::Asked { seq: 2, .. }),
        "the peer's second request is handed over"
    );
    let unencodable = host.answer(run, 2, RunReply::Model(vec![0; MAX_FRAME_BODY_LEN]));
    assert!(
        refused(&unencodable),
        "a reply past the frame bound is Refused"
    );
    assert!(
        matches!(&unencodable, Err(error)
            if error.detail() == "the reply fails to encode or passes the frame bound"),
        "the refusal's detail is the named reason alone and holds no byte of the reply: {unencodable:?}"
    );
    assert!(
        peer::gone(report.pid),
        "the answer that refuses the reply reaps the child"
    );
    assert_eq!(host.poll(run), Ok(RunPoll::Ended(RunEnd::Broken)));
    assert_eq!(
        rest.read(),
        peer::DRAINED,
        "a reply past the frame bound reaches the peer in no form: the peer reads no byte between reply 1 and its input's end, and marks that end"
    );

    let rest = peer::Rest::new();
    host.0
        .set_launch(rest.named(peer::launch(CASE, "report-then-ask", 0, REFUSAL_GRACE)));
    let run = run_id(7);
    let report = host.started(run);
    assert!(
        matches!(host.awaited(run), RunPoll::Asked { seq: 2, .. }),
        "the peer's second request is handed over"
    );
    let scope = ScopeId::mint(Timestamp::from_millis(1), 1).expect("a time inside the id range");
    let mut later = Task::new(
        peer::task(),
        Serves::Goal,
        scope,
        CompartmentId::of(scope),
        Timestamp::from_millis(3),
    );
    later.schema_version = SchemaVersion::new(2).expect("a version");
    let unencodable = host.answer(run, 2, RunReply::Record(Record::Task(later)));
    assert!(
        matches!(&unencodable, Err(error) if error.kind() == PortErrorKind::Refused
            && error.detail() == "the reply fails to encode or passes the frame bound"),
        "a small reply that fails to encode is Refused with the named reason alone: {unencodable:?}"
    );
    assert!(
        peer::gone(report.pid),
        "the answer that refuses the reply reaps the child"
    );
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Ended(RunEnd::Broken)),
        "a reply that fails to encode ends the run as Broken"
    );
    assert_eq!(
        rest.read(),
        peer::DRAINED,
        "a reply that fails to encode reaches the peer in no form: the peer reads no byte between reply 1 and its input's end, and marks that end"
    );

    host.0.set_launch(peer::launch_line(
        "exec \"$0\" \"$@\" 3>&1 1>&2 0</dev/null",
        CASE,
        "report-then-stall",
        0,
        GRACE,
    ));
    let run = run_id(5);
    let report = host.started(run);
    assert_eq!(
        host.awaited(run),
        RunPoll::Ended(RunEnd::Exited),
        "a failed write of reply 1 to a peer whose input is closed ends the run as Exited"
    );
    assert!(
        peer::gone(report.pid),
        "the poll that observes the failed write reaps the child"
    );
}

/// When a peer outlives its input, `stop` takes at least `GRACE` to return and the peer has exited by then: the
/// kill at the grace's end reaps it inside the attempt's deadline, so `stop` answers `Ok`.
fn stop_holds_the_whole_grace(host: &Host) {
    host.0.set_launch(peer::launch(CASE, "linger", 0, GRACE));
    let run = run_id(8);
    let report = host.started(run);
    host.checked(run, 2);
    let pid = report.pid;
    let start = Instant::now();
    let watch = std::thread::spawn(move || {
        loop {
            let entry = peer::stat(pid);
            let seen = start.elapsed();
            if seen > GRACE {
                return None;
            }
            if !matches!(entry, Some((state, _, _)) if state != 'Z' && state != 'X') {
                return Some(seen);
            }
            std::thread::sleep(PACE);
        }
    });
    let stopped = host.stop(run);
    let waited = start.elapsed();
    assert_eq!(
        stopped,
        Ok(()),
        "stop on a peer that outlives its input's end is Ok: the kill reaps it inside the deadline"
    );
    assert!(
        waited >= GRACE,
        "stop returns no sooner than the grace of {GRACE:?}: it returned after {waited:?}"
    );
    assert_eq!(
        watch.join().expect("the watch of the peer's entry returns"),
        None,
        "each read of the peer's entry that ends inside {GRACE:?} of the stop's start finds a live process, so no kill reaches the peer ahead of the grace's end"
    );
    assert!(
        peer::gone(report.pid),
        "the kill at the grace's end leaves no process under the peer's id"
    );
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Ended(RunEnd::Stopped)),
        "the run ends as Stopped"
    );
}

/// The end sequence closes the peer's input and kills the peer only if it still runs after `REFUSAL_GRACE`:
/// `stop` returns once the peer exited at its input's end, and the helper that only a living peer ends is gone.
/// An end sequence that leaves the input open kills the peer at the grace's end and leaves the helper, as a kill
/// inside the grace does.
fn stop_lets_a_peer_exit_at_its_inputs_end(host: &Host) {
    host.0
        .set_launch(peer::launch(CASE, "tidy", 0, REFUSAL_GRACE));
    let run = run_id(6);
    let report = host.started(run);
    let helper = helper_of(host.awaited(run));
    assert_eq!(
        host.answer(run, 2, RunReply::Stepped),
        Ok(()),
        "answer 2 is accepted"
    );
    assert!(
        matches!(host.awaited(run), RunPoll::Asked { seq: 3, .. }),
        "request 3 is handed over once reply 2 was written whole, so the stop finds no reply in flight"
    );
    assert!(
        matches!(peer::stat(helper), Some((state, parent, _)) if state != 'Z' && parent == report.pid),
        "the peer's helper runs as the peer's child before the stop"
    );
    assert_eq!(
        host.stop(run),
        Ok(()),
        "stop on a peer that exits at its input's end is Ok"
    );
    assert!(peer::gone(report.pid), "the peer's id is gone from /proc");
    assert!(
        peer::gone(helper),
        "the peer ended its helper before it exited: the end sequence closed the input and sent no kill inside the grace"
    );
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Ended(RunEnd::Stopped)),
        "the run ends as Stopped"
    );
}

fn helper_of(poll: RunPoll) -> u32 {
    match poll {
        RunPoll::Asked {
            seq: 2,
            request: RunRequest::ModelCall(bytes),
        } => u32::from_le_bytes(bytes.try_into().expect("request 2 holds four bytes")),
        other => panic!("request 2 names the peer's helper: {other:?}"),
    }
}

/// The `answer` that refuses a reply closes the peer's input and waits out the grace before any kill, so the
/// tidy peer ends its helper before it exits.
fn a_refusing_answer_waits_the_grace(host: &Host) {
    let rest = peer::Rest::new();
    host.0
        .set_launch(rest.named(peer::launch(CASE, "tidy", 0, REFUSAL_GRACE)));
    let run = run_id(10);
    let report = host.started(run);
    let helper = helper_of(host.awaited(run));
    assert_eq!(
        host.answer(run, 2, RunReply::Stepped),
        Ok(()),
        "answer 2 is accepted"
    );
    assert!(
        matches!(host.awaited(run), RunPoll::Asked { seq: 3, .. }),
        "request 3 is handed over once reply 2 was written whole, so no reply is in flight at the refusal"
    );
    assert!(
        matches!(peer::stat(helper), Some((state, parent, _)) if state != 'Z' && parent == report.pid),
        "the peer's helper runs as the peer's child before the refusal"
    );
    let refused = host.answer(run, 3, RunReply::Model(vec![0; MAX_FRAME_BODY_LEN]));
    assert!(
        matches!(&refused, Err(error) if error.kind() == PortErrorKind::Refused
            && error.detail() == "the reply fails to encode or passes the frame bound"),
        "a reply past the frame bound is Refused with the named reason: {refused:?}"
    );
    assert!(peer::gone(report.pid), "the refusing answer reaps the peer");
    assert!(
        peer::gone(helper),
        "the peer ended its helper before it exited: the refusing answer closed the input and waited out the grace"
    );
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Ended(RunEnd::Broken)),
        "the refused reply ends the run as Broken"
    );
    assert_eq!(
        rest.read(),
        peer::DRAINED,
        "the refused reply 3 reaches the peer in no form: the peer reads no byte between reply 2 and its input's end, and marks that end"
    );
}

#[test]
fn the_cases_write_nothing_on_standard_output() {
    peer::silent("the_cases_write_nothing_on_standard_output");
}

#[test]
fn the_tracing_wait_paces_on_through_a_dead_line_and_a_failed_read_while_the_entry_stands() {
    let failed = |number| Err(std::io::Error::from_raw_os_error(number));
    let dead_line = || Ok(b"7 (sh) X 0 -1 -1 0".to_vec());
    let mut reads = vec![
        Ok(b"7 (sh) t 5 7 7 0".to_vec()),
        Ok(b"7 (sh) Z 0 -1 -1 0".to_vec()),
        failed(3),
        failed(2),
        dead_line(),
    ];
    peer::tracing_stop(
        7,
        || reads.pop().expect("the wait returns at the read of t"),
        || true,
    );
    assert!(
        reads.is_empty(),
        "the wait paces on through an X line, two failed reads and a Z line of process group -1 while the entry stands, and returns at t"
    );
    let bad_group = "/proc/7/stat reads: a stat line holds a process group: -2";
    let gone = "7 exited ahead of a tracing stop";
    for (line, stands, held) in [
        ("7 (sh) S 5 -2 7 0", true, bad_group),
        ("7 (sh) X 5 -2 7 0", false, gone),
    ] {
        let mut reads = vec![b"7 (sh) t 5 7 7 0".to_vec(), line.as_bytes().to_vec()];
        let wait = std::panic::AssertUnwindSafe(|| {
            peer::tracing_stop(
                7,
                || reads.pop().map(Ok).expect("the wait reads a t line"),
                || stands,
            );
        });
        let Err(refused) = std::panic::catch_unwind(wait) else {
            panic!("the wait fails at the stat line {line}");
        };
        let message = refused
            .downcast_ref::<String>()
            .expect("the wait's failure holds its message");
        assert!(
            message.contains(held),
            "the failure at the stat line {line} names {held}: {message}"
        );
        assert_eq!(
            reads.len(),
            1,
            "the wait fails at {line}, its first read, and leaves the t line unread"
        );
    }

    for (stands, due) in [(false, 1), (true, ZOMBIE_PACES + 1)] {
        let mut reads = 0;
        let wait = std::panic::AssertUnwindSafe(|| {
            peer::tracing_stop(
                7,
                || {
                    reads += 1;
                    if reads % 2 == 0 {
                        dead_line()
                    } else {
                        failed(2)
                    }
                },
                || stands,
            );
        });
        let failed = std::panic::catch_unwind(wait)
            .expect_err("the wait for a tracing stop of a peer that shows no process line fails");
        let message = failed
            .downcast_ref::<String>()
            .expect("the wait's failure holds its message");
        assert!(
            message.contains("exited ahead of a tracing stop")
                && message.contains("PTRACE_TRACEME"),
            "the failure names the peer's exit and the trace requirement: {message}"
        );
        assert_eq!(
            reads, due,
            "with the entry standing ({stands}) the wait fails at read {due} of a failed read or an X line"
        );
    }
}
