use std::fs::File;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use tod::serve::run::{Stepped, Woke};
use tod::serve::stop::Stop;
use tod_core::ports::runner::{PeerMove, RunEnd, RunPoll, Runner, ScriptedPeer, Submitted};
use tod_core::records::{DestinationId, EffectKind};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, Step, StepEnd};
use tod_kernel::{EndCause, PassKind};
use tod_runner_child::ChildRunner;

use crate::configured::{self, BODY, Client, Door, PRICE_IN, PRICE_OUT};
use crate::peer::{self, GRACE, HANG_GUARD, Part, Peer, guarded, run_id, task};
use crate::replay::EMPTY;
use crate::support::{self, Case, Log, START, StoreClock};

const PART: &str = "held_run::part";
const TURNS: usize = 3;

#[test]
fn part() {
    peer::play(|role, _| match role.strip_prefix("unread ") {
        Some(gate) => {
            let gate = PathBuf::from(gate);
            Part::Peer(Box::new(move |peer: &mut Peer| {
                peer.send(&RunRequest::WakeContext);
                // SAFETY: `close` takes one integer, and this process reads its input no more.
                assert_eq!(unsafe { libc::close(0) }, 0);
                pass(&gate);
                peer.stall();
            }))
        }
        None if role.starts_with("paid ") => paid(PathBuf::from(&role[5..])),
        None => Part::script(Turns(role.into(), TURNS)),
    });
}

fn paid(gate: PathBuf) -> Part {
    let (kind, to) = (EffectKind::new("report"), DestinationId::new("private"));
    let report = EffectRequest::new(kind.expect("a kind"), to.expect("a name"), vec![]);
    Part::Peer(Box::new(move |peer: &mut Peer| {
        peer.send(&RunRequest::WakeContext);
        if let Some(RunReply::WakeContext(context)) = peer.reply() {
            let step = Step::new(context.pending_events, vec![], vec![], StepEnd::Finish);
            peer.send(&RunRequest::ProviderCall(BODY.into()));
            assert!(peer.reply().is_some(), "an answer");
            peer.send(&RunRequest::RequestEffect(report));
            assert!(peer.reply().is_some(), "a state");
            pass(&gate);
            peer.send(&RunRequest::CommitStep(step));
            peer.drain();
        }
    }))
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

fn gate(case: &Case, name: &str) -> PathBuf {
    let gate = case.root().join(name);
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
    let (gate, words) = (gate(&case, "gate"), Arc::new(AtomicUsize::new(0)));
    let (wake, woken) = mpsc::channel();
    let (seen, opened, mut waits) = (log.clone(), gate.clone(), 0);
    let wait = Box::new(move |_| {
        assert_eq!(woken.try_recv(), Err(mpsc::TryRecvError::Empty), "{waits}");
        let relayed = count(&seen, |did| matches!(did, PassKind::Relayed(_)));
        assert_eq!(relayed, TURNS.min(waits.max(1) - 1), "wait {waits}");
        match waits {
            0 => door.accept(EMPTY),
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
fn a_last_step_that_a_busy_store_refuses_reads_healthy_with_no_lease_and_leaves_one_report() {
    let (case, clock) = (Case::new("start-busy"), StoreClock::at(START));
    let keys = support::keys();
    let (client, door, log) = (Client::new(&keys), Door::new(&keys), Log::default());
    let refused = |did: &PassKind| *did == PassKind::Ended(EndCause::Unsettled);
    let ran = catch_unwind(AssertUnwindSafe(|| {
        let (gate, layout) = (gate(&case, "gate"), case.layout());
        let role = format!("paid {}", gate.display());
        let (seen, time, mut turn) = (log.clone(), clock.clone(), 0);
        let (lock, (under, locked)) = (Arc::new(Mutex::new(None)), mpsc::channel());
        let (held, inside, logged) = (Arc::clone(&lock), door.clone(), log.stops());
        let stops = support::stops(move |stop| {
            logged(stop);
            if matches!(stop, Stop::Stepped(Stepped::Passed(pass)) if refused(&pass.did)) {
                let _ = under.send(inside.health());
                drop(held.lock().expect("the lock's place").take());
            }
        });
        let wait = Box::new(move |_| {
            let leased = matches!(turn, 1 | 5);
            let doc = locked.try_recv().unwrap_or_else(|_| door.health());
            let moved = |did: &PassKind| matches!(did, PassKind::Relayed(_) | PassKind::Ended(_));
            if count(&seen, moved) < [0, 3, 4, 4, 4, 7, 8][turn] {
                assert_eq!(doc["leases_held"], 1, "a run is under way: {doc}");
                return Woke::Again;
            }
            let own = ["state", "pending", "oldest_pending_age_ms"];
            let [state, pending, old] = own.map(|name| &doc["sources"][0][name]);
            let read = serde_json::json!([doc["status"], doc["leases_held"], state, pending, old]);
            let age = (1..6).contains(&turn).then(|| time.now() - START);
            let (state, pending) = age.map_or(("quiet", 0), |_| ("busy", 1));
            let stands = serde_json::json!(["healthy", u8::from(leased), state, pending, age]);
            assert_eq!(read, stands, "turn {turn}");
            if turn == 6 {
                let read = door.reports();
                assert_eq!(read["reports"].as_array().map(Vec::len), Some(1), "{read}");
                let cost = 2 * (2 * PRICE_IN + 5 * PRICE_OUT);
                assert_eq!(read["facts"][0]["cost_billionths"], cost, "two paid runs");
                return Woke::Done;
            }
            time.advance([0, 0, 1, LEASE_TERM_MS - 1, 1, 0, 0][turn]);
            match turn {
                0 => door.accept(EMPTY),
                // `BEGIN IMMEDIATE` waits for `lock` under the busy handler that `open_file` installs with `BUSY_TIMEOUT`.
                1 => *lock.lock().expect("the lock's place") = crate::projects::write_lock(&layout),
                _ => {}
            }
            if leased {
                open(&gate);
            }
            turn += 1;
            Woke::Again
        });
        let mut host = support::host(&clock, wait, stops);
        host.on_launch = Arc::new(move |_| peer::launch(PART, &role, 0, GRACE));
        configured::entry(case.root(), host, &client.program(), configured::names())
    }));
    client.finish();
    case.finish();
    assert_eq!(ran.unwrap_or_else(|failed| resume_unwind(failed)), 0);
    assert_eq!(count(&log, refused), 1);
}

#[test]
fn the_runner_gives_a_word_where_a_reply_is_lost() {
    let case = Case::new("start-unread");
    let gate = gate(&case, "gate");
    let role = format!("unread {}", gate.display());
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
    assert_eq!(polled(), Ok(RunPoll::Asked { seq: 1, request }));
    open(&gate);
    let unread = runner.answer(run_id(1), task(), 1, RunReply::Stepped);
    assert_eq!(unread, Ok(()), "the peer closed its input");
    assert_eq!(polled(), Ok(RunPoll::Ended(RunEnd::Exited)));
    drop(runner);
    case.finish();
}

#[test]
fn a_run_keeps_the_function_of_its_submit_and_that_function_can_poll_the_runner() {
    let case = Case::new("start-called");
    let gate = gate(&case, "gate");
    let role = gate.to_str().expect("a UTF-8 path");
    let host = peer::Host::new(peer::launch(PART, role, 0, GRACE));
    let (polls, polled) = mpsc::channel();
    let own = Arc::downgrade(&host.0);
    host.0.on_ready(|| {});
    host.0.on_ready(move || {
        let polled = own.upgrade().map(|runner| runner.poll(run_id(1), task()));
        let _ = polls.send(polled);
    });
    assert_eq!(host.submit(run_id(1)), Ok(Submitted::New));
    let (later, words) = mpsc::channel();
    host.0.on_ready(move || {
        let _ = later.send(());
    });
    open(&gate);
    let polled = polled.recv_timeout(HANG_GUARD);
    let polled = polled.expect("the function of the submit polls the runner");
    let request = RunRequest::WakeContext;
    assert_eq!(polled, Some(Ok(RunPoll::Asked { seq: 1, request })));
    let later = words.try_recv();
    assert_eq!(later, Err(mpsc::TryRecvError::Empty), "the later function");
    drop(host);
    case.finish();
}

const UNREAD: &str = "held_run::unread";

#[test]
fn unread() {
    peer::play(|_, _| {
        Part::Peer(Box::new(|peer: &mut Peer| {
            peer.write_raw(&[0; tod_runner_child::wire::HEADER_LEN]);
        }))
    });
}

#[test]
fn a_request_that_does_not_read_gives_a_word() {
    let host = peer::Host::new(peer::launch(UNREAD, "", 0, GRACE));
    let (ready, word) = mpsc::channel();
    host.0.on_ready(move || {
        let _ = ready.send(());
    });
    assert_eq!(host.submit(run_id(1)), Ok(Submitted::New));
    let word = word.recv_timeout(HANG_GUARD);
    word.expect("the word of a request that does not read");
    assert_eq!(host.poll(run_id(1)), Ok(RunPoll::Ended(RunEnd::Broken)));
}
