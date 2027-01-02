use std::iter;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

use tod::link::ProgramEnd::Exit;
use tod::peer::Cause::{Call, Frame, Host, Link, Program, Turn};
use tod::peer::{Course, Event, Move, host, host::over, run_course};

use super::*;
use crate::support::{self, Case};

/// Under this flag the system refuses the peer's wait on two descriptors, by a limit of one.
static REFUSED: AtomicBool = AtomicBool::new(false);

/// Sets the process's limit of descriptors. Those that stand stay open.
fn limited(most: u64) {
    let (rlim_cur, rlim_max) = (most, most);
    let most = libc::rlimit { rlim_cur, rlim_max };
    // SAFETY: `setrlimit` reads `most` alone.
    assert_eq!(
        unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const most) },
        0
    );
}

/// A link that wrote its frames ahead of the peer's first read. With `true` its output stays open behind them.
struct Written(Vec<u8>, bool, PipeWriter);

impl Hosting for Written {
    type Input = PipeWriter;
    type Output = PipeReader;
    type Child = Option<PipeWriter>;

    fn start(self) -> io::Result<(PipeWriter, PipeReader, Option<PipeWriter>)> {
        let (output, mut frames) = io::pipe()?;
        frames.write_all(&self.0)?;
        Ok((self.2, output, self.1.then_some(frames)))
    }

    fn watched(output: &PipeReader) -> Option<BorrowedFd<'_>> {
        if REFUSED.load(SeqCst) {
            limited(1);
        }
        Some(output.as_fd())
    }

    fn end(_: Option<PipeWriter>) -> io::Result<bool> {
        Ok(true)
    }
}

/// `Asking` asks the host for more behind each end of its session but a whole turn.
struct Asking;

impl Course for Asking {
    fn next(&mut self, event: Event) -> Move {
        match event {
            Event::Context(_) => Move::Session,
            Event::Ended(end, _) if end != TurnEnd::EndTurn => Move::Ask(RunRequest::WakeContext),
            _ => Move::Exit,
        }
    }

    fn call_cap(&self) -> Option<u32> {
        None
    }
}

/// The host's wire holds `ahead` from the start. Behind the call it gets `late` and closes, or stays open with `None`. The
/// result is the run's end, the count of requests behind the call and the bytes that the link's input took.
fn crossed(
    ahead: &[RunReply],
    late: Option<&[RunReply]>,
    frames: &[u8],
) -> (Ended, usize, Vec<u8>) {
    let [
        (input, mut host),
        (mut asked, output),
        (mut answers, written),
    ] = [(); 3].map(|()| io::pipe().expect("a pipe"));
    let replied = |host: &mut PipeWriter, replies: &[RunReply]| {
        let frames = replies.iter().map(wire::reply_frame);
        let frames: Result<Vec<_>, _> = frames.collect();
        let written = host.write_all(&frames.expect("the replies encode").concat());
        written.expect("the wire takes the replies");
    };
    replied(&mut host, &[&[context()], ahead].concat());
    let silent = late.is_some() && frames.is_empty();
    let link = Written([&call(b"x"), frames].concat(), silent, written);
    let wired = over(fs::File::from(OwnedFd::from(input)), output);
    let run = thread::spawn(move || run_course(wired, Some(link), &mut Asking).0);
    let mut next = || wire::read_request(&mut asked).expect("a request or the end");
    let call = RunRequest::ProviderCall(b"x".to_vec());
    assert_eq!([next(), next()], [RunRequest::WakeContext, call].map(Some));
    let mut open = Some(host);
    if let (Some(late), Some(host)) = (late, &mut open) {
        replied(host, late);
        open = None;
    }
    let further = next().into_iter().count();
    drop(open);
    let further = further + iter::from_fn(next).count();
    let ended = run.join().expect("the peer's loop");
    let mut answer = Vec::new();
    io::copy(&mut answers, &mut answer).expect("the link's input");
    (ended, further, answer)
}

#[test]
fn the_host_s_answer_goes_ahead_of_the_link_s_end_and_a_silent_link_is_waited_out() {
    let [busy, denied] = [RunRefusal::Busy, RunRefusal::Denied];
    let Entry::Wrote(answer) = answered(b"a") else {
        unreachable!("an answer is written");
    };
    let (none, whole, turn) = (&[][..], end(TurnEnd::EndTurn), Turn(TurnEnd::EndTurn));
    let (denies, twice) = ([refused(denied)], [busy; 2].map(refused));
    let (both, late) = ([model(b"a")], [refused(busy), model(b"a")]);
    for (ahead, late, frames, cause, further, answer) in [
        (&both[..], None, none, Host, 1, &answer[..]),
        (&[], Some(&late[..]), &whole, turn, 1, &answer),
        (&[], Some(&denies), none, Call(denied), 0, none),
        (&[], Some(&twice), none, Call(busy), 1, none),
        (&[], Some(&[]), none, Host, 1, none),
    ] {
        let expected = (unfinished(cause), further, answer.to_vec());
        assert_eq!(crossed(ahead, late, frames), expected, "{ahead:?} {late:?}");
    }
}

/// The answer stands on the wire as the system refuses the wait. A peer with no session has no descriptor to spare.
#[test]
fn a_refused_wait_ends_the_run_as_a_host_fault_and_a_plain_peer_needs_no_descriptor() {
    let name = "peer_loop::crossed_end::a_refused_wait_ends_the_run_as_a_host_fault_and_a_plain_peer_needs_no_descriptor";
    if let Some((role, _)) = support::role() {
        if role == "refused" {
            REFUSED.store(true, SeqCst);
            let ended = crossed(&[model(b"a")], None, &end(TurnEnd::MaxTokens));
            eprintln!("{}", ended == (unfinished(Host), 0, vec![]));
        } else {
            limited(3);
            let (image, words) = Default::default();
            eprintln!(
                "{:?}",
                host::run(LinkProcess { image, words }, None, None, false)
            );
        }
        std::process::exit(0);
    }
    let case = Case::new("peer-limits");
    let context = wire::reply_frame(&context()).expect("the reply encodes");
    fs::write(case.root().join("context"), context).expect("the peer's input");
    for (role, said) in [("refused", "true\n"), ("plain", "OutsideTest\n")] {
        let mut peer = support::rerun(name, role, case.root(), &[]);
        peer.stdin(fs::File::open(case.root().join("context")).expect("the input"));
        let ran = guarded("the peer", move || peer.stdout(Stdio::null()).output());
        let errors = String::from_utf8(ran.expect("the peer's exit").stderr);
        assert_eq!(errors.as_deref(), Ok(said), "{role}");
    }
    case.finish();
}

#[test]
fn a_link_that_ends_under_a_silent_host_ends_the_run_with_no_further_request() {
    let stopped = end(TurnEnd::MaxTokens);
    for (frames, cause) in [
        (&[][..], Link),
        (&[2, 9], Link),
        (&[5, 9], Frame),
        (&call(b"y"), Frame),
        (&[&stopped[..], &[0]].concat(), Frame),
        (&stopped, Turn(TurnEnd::MaxTokens)),
        (b"\x05\x05\0\0\0\0\x03\0\0\0", Program(Exit(3))),
    ] {
        let expected = (unfinished(cause), 0, vec![]);
        assert_eq!(crossed(&[], None, frames), expected, "{frames:?}");
    }
}
