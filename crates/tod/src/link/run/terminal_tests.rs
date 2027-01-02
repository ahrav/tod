use super::*;
use crate::link::{LinkFrame, read_link, write_call};
use std::io::{Seek, SeekFrom};
use std::os::fd::OwnedFd;
use std::sync::{Arc, TryLockError, mpsc};
use std::time::Duration;

fn errors(stream: impl Into<OwnedFd>) -> Errors {
    let (stream, kept) = (stream.into().into(), Mutex::default());
    Errors { stream, kept }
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

/// A program that ended well can have left the turn's last answer to a process of its own.
#[test]
fn a_program_has_failed_behind_a_signal_or_a_status_other_than_0_alone() {
    for (script, failed) in [
        ("exit 0", false),
        ("exit 1", true),
        ("kill -9 $$", true),
        ("read -r end", false),
    ] {
        let mut program = Command::new("/bin/sh");
        let program = program.args(["-c", script]).stdin(Stdio::piped());
        let mut program = program.spawn().unwrap();
        let (output, mut left) = io::pipe().unwrap();
        left.write_all(b"line").unwrap();
        let session = Arc::new(Session {
            output: Mutex::new(File::open("/dev/null").unwrap()),
            errors: errors(File::open("/dev/null").unwrap()),
            place: PathBuf::new(),
            program: Mutex::default(),
        });
        let input = program.stdin.take();
        let id = program.id();
        while script != "read -r end" && tod_host_os::sigchld::end_of(id).is_none() {
            thread::yield_now();
        }
        *session.program.lock().unwrap() = Some(program);
        assert_eq!(session.has_failed(), failed, "{script}");
        if failed {
            let mut read = String::new();
            let mut lines = Lines(OwnedFd::from(output).into(), Arc::clone(&session));
            lines.read_to_string(&mut read).unwrap();
            assert_eq!(read, "line", "{script}: the bytes ahead of the end");
        }
        drop((input, left));
        let ended = session.program.lock().unwrap().take();
        ended.unwrap().wait().unwrap();
    }
}

#[test]
fn the_words_still_in_the_pipe_are_taken_while_another_process_holds_the_stream_open() {
    let (errors, mut held) = Errors::piped().unwrap();
    // A pipe of one page of 4,096 bytes takes the whole write.
    let bytes: Vec<u8> = (0..=250).cycle().take(3_000).collect();
    held.write_all(&bytes).unwrap();
    assert_eq!(*errors.rest(), bytes[bytes.len() - WORDS_MAX..]);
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
    assert!(rest.capacity() < 65_536, "{} bytes", rest.capacity());
}

#[test]
fn a_document_that_reads_as_no_byte_behind_its_observed_length_is_no_document() {
    assert_eq!(read_document(io::empty(), 1), None);
}
