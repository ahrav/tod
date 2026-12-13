#[path = "support/peer.rs"]
mod peer;

use std::fs::File;
use std::io::{Read, Write, pipe};
use std::os::fd::AsRawFd;
use std::thread;
use std::time::Duration;

use peer::{GRACE, Host, PACE, Part, run_id};
use tod_core::ports::runner::{RunPoll, Submitted};
use tod_core::run::RunRequest;

const CASE: &str = "drop_honors_each_runs_grace";

fn roles(role: &str, seed: u64) -> Part {
    match role {
        "stall" => Part::Peer(Box::new(|peer| {
            peer.report();
            peer.checked();
            peer.stall();
        })),
        "observe" => Part::Peer(Box::new(move |peer| {
            let short = u32::try_from(seed).expect("the other peer's pid");
            let (reader, mut writer) = pipe().expect("a witness pipe");
            let path = format!("/proc/{}/fd/{}", std::process::id(), reader.as_raw_fd());
            peer.send(&RunRequest::ModelCall(path.into_bytes()));
            peer.drain();
            for _ in 0..peer::IDLE_BOUND {
                if peer::gone(short) {
                    writer
                        .write_all(b"reaped")
                        .expect("the host holds the reader");
                    break;
                }
                thread::sleep(PACE);
            }
        })),
        _ => panic!("unknown role {role}"),
    }
}

#[test]
fn drop_honors_each_runs_grace() {
    peer::play(roles);
    let host = Host::new(peer::launch(CASE, "stall", 0, Duration::ZERO));
    let short = host.started(run_id(2));
    host.checked(run_id(2), 2);
    host.0
        .set_launch(peer::launch(CASE, "observe", short.pid.into(), GRACE));
    let long = run_id(1);
    assert_eq!(host.submit(long), Ok(Submitted::New));
    let RunPoll::Asked {
        request: RunRequest::ModelCall(path),
        ..
    } = host.awaited(long)
    else {
        panic!("the observer sends the witness pipe's path");
    };
    let mut witness = File::open(str::from_utf8(&path).expect("an ASCII proc path"))
        .expect("the host opens the observer's pipe");
    let seen = peer::guarded("drop and witness", move || {
        drop(host);
        let mut seen = String::new();
        witness
            .read_to_string(&mut seen)
            .expect("the witness pipe closes");
        seen
    });
    assert_eq!(
        seen, "reaped",
        "the shorter grace expires while the observer lives"
    );
}
