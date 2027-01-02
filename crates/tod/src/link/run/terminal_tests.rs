use super::*;
use crate::link::{LinkFrame, read_link, write_call};
use std::io::{Seek, SeekFrom};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::{process::CommandExt, thread::JoinHandleExt};
use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
use std::sync::{Arc, TryLockError, mpsc};
use std::time::Duration;

fn errors(stream: impl Into<OwnedFd>) -> Errors {
    let (stream, kept) = (stream.into().into(), Mutex::default());
    Errors { stream, kept }
}

/// The bound stands ahead of the 60 s at which the profile of nextest ends the cases that it names.
fn guarded<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, returned) = mpsc::channel();
    thread::spawn(move || sender.send(run()));
    let ended = returned.recv_timeout(Duration::from_secs(50));
    ended.expect("the reads end under their guard")
}

#[test]
fn a_peer_that_receives_the_complete_end_cannot_claim_the_exit_or_append_a_call() {
    let end = LinkFrame::End(TurnEnd::EndTurn, b"{}".to_vec());
    received(b"\x02\x03\x00\x00\x00\x01{}", end);
    let (ended, words) = (ProgramEnd::Exit(3), b"w".to_vec());
    let failed = LinkFrame::Failed { ended, words };
    received(b"\x05\x06\x00\x00\x00\x00\x03\x00\x00\x00w", failed);
}

fn received(frame: &[u8], expected: LinkFrame) {
    let (mut output, pipe) = io::pipe().unwrap();
    let session = Arc::new(Session {
        output: Mutex::new(File::from(OwnedFd::from(pipe))),
        program: Mutex::new(None),
        errors: errors(File::open("/dev/null").unwrap()),
        place: PathBuf::new(),
    });
    let publishing = session.output.lock().unwrap();
    let peer = Arc::clone(&session);
    let (pending, queued) = mpsc::sync_channel(0);
    let (exiting, at_exit) = mpsc::sync_channel(0);
    let (attempt, attempted) = mpsc::channel();
    let reader = thread::spawn(move || {
        assert!(matches!(
            peer.output.try_lock(),
            Err(TryLockError::WouldBlock)
        ));
        pending.send(()).unwrap();
        let end = read_link(&mut output);
        assert_eq!(end, Ok(expected));
        at_exit.recv_timeout(Duration::from_secs(10)).unwrap();
        let outside = matches!(peer.program.try_lock(), Err(TryLockError::WouldBlock));
        let appended = match peer.output.try_lock() {
            Ok(mut output) => write_call(&mut *output, b"late").is_ok(),
            Err(TryLockError::WouldBlock) => false,
            Err(error) => panic!("{error}"),
        };
        attempt.send((outside, appended)).unwrap();
        drop(peer);
        let mut rest = Vec::new();
        output.read_to_end(&mut rest).unwrap();
        rest
    });
    queued.recv_timeout(Duration::from_secs(10)).unwrap();
    session.publish(publishing, frame, |status| {
        assert_eq!(status, Exit::Ran);
        exiting.send(()).unwrap();
        let (outside_blocked, appended) = attempted.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            outside_blocked,
            "outside termination can still choose status 1"
        );
        assert!(!appended, "the peer wrote a call after receiving the end");
    });
    drop(session);
    assert!(reader.join().unwrap().is_empty());
}

#[test]
fn signal_9_reads_as_the_links_kill_unless_the_program_had_ended_ahead_of_it() {
    for (raw, before, expected) in [
        (9, true, ProgramEnd::Signal(9)),
        (9, false, ProgramEnd::Killed),
        (15, false, ProgramEnd::Signal(15)),
        (3 << 8, false, ProgramEnd::Exit(3)),
        (9 << 8, true, ProgramEnd::Exit(9)),
        (9 << 8, false, ProgramEnd::Exit(9)),
    ] {
        assert_eq!(ended(ExitStatus::from_raw(raw), before), expected);
    }
}

#[test]
fn a_program_has_failed_behind_a_signal_or_a_status_other_than_0_alone() {
    guarded(each_program_s_output_ends_by_its_failure);
}

/// A program that ended well can have left the turn's last answer to a process of its own. `left` is such a process's end of
/// the output: it writes at the first look and at the second one, and it stays open.
fn each_program_s_output_ends_by_its_failure() {
    for (script, failed) in [
        ("exit 0", false),
        ("exit 1", true),
        ("kill -9 $$", true),
        ("read -r end", false),
    ] {
        let mut program = Command::new("/bin/sh");
        let program = program.args(["-c", script]).stdin(Stdio::piped());
        let mut program = program.spawn().unwrap();
        let (output, left) = nowait::pipe().unwrap();
        (&left).write_all(b"ahead").unwrap();
        let session = Arc::new(Session {
            output: Mutex::new(File::open("/dev/null").unwrap()),
            errors: errors(File::open("/dev/null").unwrap()),
            place: PathBuf::new(),
            program: Mutex::default(),
        });
        let input = program.stdin.take();
        let id = program.id();
        while script != "read -r end" && tod_host_os::sigchld::end_of(id).is_none() {}
        *session.program.lock().unwrap() = Some(program);
        assert_eq!(session.has_failed(), failed, "{script}");
        let mut says = [&b"between"[..], b"late"].into_iter();
        let mut looked = Instant::now();
        let look = || {
            looked = Instant::now();
            (&left).write_all(says.next().unwrap_or_default()).unwrap();
            session.has_failed()
        };
        let (mut lines, mut read) = (Lines(output, look, Instant::now(), None), String::new());
        lines.by_ref().take(16).read_to_string(&mut read).unwrap();
        let (expected, more) = [("aheadbetweenlate", 4), ("aheadbetween", 0)][usize::from(failed)];
        assert_eq!(read, expected, "{script}");
        (&left).write_all(b"late").unwrap();
        assert_eq!(lines.read(&mut [0; 4]).unwrap(), more, "{script}");
        assert!(!failed || looked.elapsed() >= STEP, "{script}");
        drop(input);
        let ended = session.program.lock().unwrap().take();
        ended.unwrap().wait().unwrap();
    }
}

/// The system refuses the kill and each look behind a wait of the case's own. The process left behind keeps the group, so
/// no other process takes the program's number.
#[test]
fn a_program_seen_ended_is_waited_for_behind_a_refused_kill_and_a_refused_look() {
    for before in [true, false] {
        let mut program = Command::new("/bin/sh");
        program.args(["-c", "exec 3<&0; cat <&3 & exit 0"]);
        let program = program.process_group(0).stdin(Stdio::piped()).spawn();
        let mut held = Some(program.unwrap());
        let id = held.as_ref().unwrap().id() as i32;
        // SAFETY: `waitpid` takes a null pointer for the status.
        assert_eq!(unsafe { libc::waitpid(id, std::ptr::null_mut(), 0) }, id);
        assert_eq!(reached(&mut held, before).is_some(), before);
    }
}

#[test]
fn the_words_still_in_the_pipe_are_taken_while_another_process_holds_the_stream_open() {
    let (errors, mut held) = Errors::piped().unwrap();
    // A pipe of one page of 4,096 bytes takes the whole write.
    let bytes: Vec<u8> = (0..=250).cycle().take(3_000).collect();
    held.write_all(&bytes).unwrap();
    let rest = guarded(move || errors.rest().clone());
    assert_eq!(rest, bytes[bytes.len() - WORDS_MAX..]);
}

/// Another reader of the stream can take the byte that the wait saw.
#[test]
fn a_read_of_an_empty_error_stream_returns_at_once_and_the_stream_goes_on() {
    let (errors, _held) = Errors::piped().unwrap();
    let (sender, returned) = mpsc::channel();
    thread::spawn(move || sender.send(errors.step()));
    assert_eq!(returned.recv_timeout(Duration::from_secs(10)), Ok(None));
}

/// A file of `/proc` counts 0 bytes and gives a read its text, so the text stands for bytes written behind the count.
#[test]
fn the_read_behind_the_programs_end_takes_what_the_stream_held_and_no_more() {
    let uncounted = File::open("/proc/self/status").unwrap();
    assert_eq!(*errors(uncounted).rest(), b"");
    // The bytes past a count above 0 stand for bytes written behind it.
    let (written, mut writes) = Errors::piped().unwrap();
    writes.write_all(b"aheadbehind").unwrap();
    written.drain(&mut written.kept(), 5);
    assert_eq!(*written.kept(), b"ahead");
    let mut image = File::open(std::env::current_exe().unwrap()).unwrap();
    let mut last = [0; WORDS_MAX];
    image.seek(SeekFrom::End(-2_048)).unwrap();
    image.read_exact(&mut last).unwrap();
    image.seek(SeekFrom::End(-2_000_000)).unwrap();
    let errors = errors(image);
    let rest = errors.rest();
    assert!(*rest == last, "the last of 2,000,000 bytes");
    assert!(rest.capacity() <= 8_192, "{} bytes", rest.capacity());
}

#[test]
fn an_interrupted_read_behind_the_programs_end_is_read_again() {
    guarded(a_read_goes_on_behind_a_signal);
}

/// A stream whose read waits stands for one that a signal interrupts. The signal's handler writes the bytes of the next read.
fn a_read_goes_on_behind_a_signal() {
    static LEFT: AtomicI32 = AtomicI32::new(0);
    extern "C" fn writes(_: i32) {
        // SAFETY: `write` is async-signal-safe and reads the five bytes.
        unsafe { libc::write(LEFT.load(SeqCst), b"ahead".as_ptr().cast(), 5) };
    }
    let (waits, left) = io::pipe().unwrap();
    LEFT.store(left.as_raw_fd(), SeqCst);
    // SAFETY: All bits zero is a valid `sigaction`, with no `SA_RESTART`.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = writes as extern "C" fn(i32) as usize;
    // SAFETY: `writes` is a handler of one argument, and a null pointer asks for no older action.
    unsafe { libc::sigaction(libc::SIGUSR1, &raw const action, std::ptr::null_mut()) };
    let (sender, reader) = mpsc::channel();
    let reads = thread::spawn(move || {
        // SAFETY: `gettid` takes no argument.
        sender.send(unsafe { libc::gettid() }).unwrap();
        let errors = errors(waits);
        errors.drain(&mut errors.kept(), 5);
        errors.kept().clone()
    });
    let call = format!("/proc/self/task/{}/syscall", reader.recv().unwrap());
    let waiting = format!("{} ", libc::SYS_read);
    while !fs::read_to_string(&call).unwrap().starts_with(&waiting) {}
    // SAFETY: The thread of `reads` is not joined, so its name is valid.
    unsafe { libc::pthread_kill(reads.as_pthread_t(), libc::SIGUSR1) };
    assert_eq!(reads.join().unwrap(), b"ahead");
}

#[test]
fn a_document_that_reads_as_no_byte_behind_its_observed_length_is_no_document() {
    assert_eq!(read_document(io::empty(), 1), None);
}
