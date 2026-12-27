use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use tod::serve::run::{Stepped, Woke};
use tod_core::ports::runner::{PeerMove, RunEnd, RunPoll, Runner, ScriptedPeer, Submitted};
use tod_core::run::{MAX_FRAME_BODY_LEN, RunReply, RunRequest};
use tod_kernel::{EndCause, PassKind};
use tod_runner_child::ChildRunner;

use crate::configured::{self, Client, Door};
use crate::peer::{self, GRACE, HANG_GUARD, Part, Peer, guarded, run_id, task};
use crate::support::{self, Case, Log, START, StoreClock};

const PART: &str = "held_run::part";
const TURNS: usize = 3;
const EMPTY: &[u8] = br#"{"v":1,"feed":"dst","id":"empty","body":null}"#;

#[test]
fn part() {
    peer::play(|role, _| match role.strip_prefix("ahead ") {
        Some(gate) => {
            let gate = PathBuf::from(gate);
            Part::Peer(Box::new(move |peer: &mut Peer| {
                peer.send(&RunRequest::WakeContext);
                peer.send(&RunRequest::WakeContext);
                pass(&gate);
                peer.reply();
                // SAFETY: `close` takes one integer, and this process reads its input no more.
                assert_eq!(unsafe { libc::close(0) }, 0);
                pass(&gate);
                pass(&gate);
            }))
        }
        None => Part::script(Turns(role.into(), TURNS)),
    });
}

/// The open for reading returns once the case opens the gate for writing.
fn pass(gate: &Path) {
    drop(File::open(gate).expect("the gate opens"));
}

struct Turns(PathBuf, usize);

impl ScriptedPeer for Turns {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        pass(&self.0);
        let left = self.1.checked_sub(1);
        self.1 = left.unwrap_or_default();
        left.map_or(PeerMove::Exit, |_| PeerMove::Ask(RunRequest::WakeContext))
    }
}

fn gate(case: &Case) -> PathBuf {
    let gate = case.root().join("gate");
    let made = Command::new("mkfifo").arg(&gate).status();
    assert!(made.expect("the program mkfifo").success());
    gate
}

fn open(gate: &Path) {
    let gate = gate.to_path_buf();
    let opened = guarded("the run at its gate", || {
        File::options().write(true).open(gate)
    });
    drop(opened.expect("the gate"));
}

fn count(log: &Log, did: fn(&PassKind) -> bool) -> usize {
    let steps = log.steps().into_iter();
    let own = steps.filter(|step| matches!(step, Stepped::Passed(pass) if did(&pass.did)));
    own.count()
}

#[test]
fn the_loop_waits_while_a_held_run_has_nothing_ready_and_each_turn_ends_its_wait() {
    let (case, clock) = (Case::new("start-held"), StoreClock::at(START));
    let (keys, log) = (support::keys(), Log::default());
    let (client, door) = (Client::new(&keys), Door::new(&keys));
    let (gate, words) = (gate(&case), Arc::new(AtomicUsize::new(0)));
    let (wake, woken) = mpsc::channel();
    let (seen, opened, mut waits) = (log.clone(), gate.clone(), 0);
    let wait = Box::new(move |_| {
        assert_eq!(woken.try_recv(), Err(mpsc::TryRecvError::Empty), "{waits}");
        let relayed = count(&seen, |did| matches!(did, PassKind::Relayed(_)));
        assert_eq!(relayed, TURNS.min(waits.max(1) - 1), "wait {waits}");
        match waits {
            0 => {
                let answer = door.post("/v1/intake", EMPTY);
                assert_eq!(support::parts(&answer).0, "HTTP/1.1 202 Accepted");
            }
            turn if turn <= TURNS + 1 => open(&opened),
            _ => return Woke::Done,
        }
        waits += 1;
        let word = woken.recv_timeout(HANG_GUARD);
        word.expect("a word of the door or of the runner ends the wait");
        Woke::Again
    });
    let mut host = support::host(&clock, wait, log.stops());
    let counted = Arc::clone(&words);
    host.wake = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        let _ = wake.send(());
    });
    let role = gate.to_str().expect("a UTF-8 path").to_owned();
    host.on_launch = Arc::new(move |_| peer::launch(PART, &role, 0, GRACE));
    let names = configured::names();
    let status = configured::entry(case.root(), host, &client.program(), names);
    assert_eq!(status, 0);
    let gone = |did: &PassKind| *did == PassKind::Ended(EndCause::PeerGone);
    assert_eq!(count(&log, gone), 1);
    let words = words.load(Ordering::SeqCst);
    assert_eq!(words, 1 + TURNS + 1, "the post, each request and the exit");
    client.finish();
    case.finish();
}

#[test]
fn the_runner_gives_a_word_once_a_reply_frees_the_next_request_and_once_a_reply_is_lost() {
    let case = Case::new("start-ahead");
    let gate = gate(&case);
    let role = format!("ahead {}", gate.display());
    let runner = ChildRunner::new(peer::launch(PART, &role, 0, GRACE));
    let (ready, word) = mpsc::channel();
    runner.on_ready(move || {
        let _ = ready.send(());
    });
    assert_eq!(runner.submit(run_id(1), task()), Ok(Submitted::New));
    let polled = || {
        let word = word.recv_timeout(HANG_GUARD);
        word.expect("a word of the runner");
        runner.poll(run_id(1), task())
    };
    let request = RunRequest::WakeContext;
    let asked = |seq| {
        let request = request.clone();
        assert_eq!(polled(), Ok(RunPoll::Asked { seq, request }));
    };
    asked(1);
    let past_the_pipe = RunReply::Model(vec![0; MAX_FRAME_BODY_LEN / 2]);
    let answered = runner.answer(run_id(1), task(), 1, past_the_pipe);
    assert_eq!(answered, Ok(()));
    open(&gate);
    asked(2);
    open(&gate);
    let unread = runner.answer(run_id(1), task(), 2, RunReply::Stepped);
    assert_eq!(unread, Ok(()), "the peer closed its input");
    assert_eq!(polled(), Ok(RunPoll::Ended(RunEnd::Exited)));
    drop(runner);
    case.finish();
}
