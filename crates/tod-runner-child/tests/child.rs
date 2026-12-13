#[path = "support/peer.rs"]
mod peer;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::runner::{PeerMove, RunEnd, RunPoll, ScriptedPeer, Submitted};
use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply, RunRequest};
use tod_runner_child::Launch;

use peer::{GRACE, Host, IDLE_BOUND, PACE, Part, Peer, run_id};

const CASE: &str = "a_failed_start_leaves_the_id_free";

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
        "report-then-exit" => own(|peer| peer.report()),
        "report-then-ask" => own(|peer| {
            peer.report();
            peer.send(&RunRequest::ModelCall(Vec::new()));
            peer.drain();
        }),
        "report-then-stall" => own(|peer| {
            peer.report();
            peer.stall();
        }),
        other => panic!("no role is named {other}"),
    }
}

fn refused<T: std::fmt::Debug>(result: &Result<T, tod_core::port_error::PortError>) -> bool {
    matches!(result, Err(error) if error.kind() == PortErrorKind::Refused)
}

#[test]
fn a_failed_start_leaves_the_id_free() {
    peer::play(roles);
    let host = Host::new(
        Launch::new("/nonexistent/tod-runner-child-program")
            .arg("argword")
            .env("ENVNAME", "envword")
            .grace(GRACE),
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
}

/// The answer that first observes an end, the answer that refuses a reply and the poll behind a failed write each
/// reap the child.
fn ends_reap_their_child(host: &Host) {
    host.0
        .set_launch(peer::launch(CASE, "report-then-exit", 0, GRACE));
    let run = run_id(3);
    let report = host.started(run);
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
    assert_eq!(host.poll(run), Ok(RunPoll::Ended(RunEnd::Exited)));

    host.0
        .set_launch(peer::launch(CASE, "report-then-ask", 0, GRACE));
    let run = run_id(4);
    let report = host.started(run);
    assert!(
        matches!(host.awaited(run), RunPoll::Asked { seq: 2, .. }),
        "the peer's second request is handed over"
    );
    let unencodable = RunReply::Model(vec![0; MAX_FRAME_BODY_LEN]);
    assert!(
        refused(&host.answer(run, 2, unencodable)),
        "a reply past the frame bound is Refused"
    );
    assert!(
        peer::gone(report.pid),
        "the answer that refuses the reply reaps the child"
    );
    assert_eq!(host.poll(run), Ok(RunPoll::Ended(RunEnd::Broken)));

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
