#[path = "support/peer.rs"]
mod peer;

use tod_core::port_error::PortErrorKind;
use tod_core::ports::runner::{PeerMove, RunEnd, RunPoll, ScriptedPeer, Submitted};
use tod_core::run::RunReply;
use tod_runner_child::Launch;

use peer::{GRACE, Host, Part, run_id};

struct Ends(PeerMove);

impl ScriptedPeer for Ends {
    fn next(&mut self, _reply: Option<&RunReply>) -> PeerMove {
        self.0.clone()
    }
}

fn roles(role: &str, _seed: u64) -> Part {
    Part::script(Ends(if role == "exit" {
        PeerMove::Exit
    } else {
        PeerMove::Hang
    }))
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
        matches!(&failed, Err(error) if error.detail().contains("os error 2")
            && ["nonexistent", "argword", "ENVNAME", "envword"]
                .iter()
                .all(|word| !error.detail().contains(word))),
        "the error's detail holds the system's error number and no path, argument or pair: {failed:?}"
    );
    assert!(
        matches!(host.poll(run), Err(error) if error.kind() == PortErrorKind::Refused),
        "the id stays free"
    );
    host.0.set_launch(peer::launch(
        "a_failed_start_leaves_the_id_free",
        "hang",
        0,
        GRACE,
    ));
    assert_eq!(host.submit(run), Ok(Submitted::New), "the free id is new");
    assert_eq!(
        host.poll(run),
        Ok(RunPoll::Idle),
        "the hanging peer's run is live"
    );
    assert_eq!(host.stop(run), Ok(()), "stop on a live run is Ok");
    assert_eq!(peer::children(), Vec::new(), "the stop reaps the child");
    host.0.set_launch(peer::launch(
        "a_failed_start_leaves_the_id_free",
        "exit",
        0,
        GRACE,
    ));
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
}
