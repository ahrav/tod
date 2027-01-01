use super::*;
use crate::link::{LinkFrame, read_link, write_call};
use std::os::fd::OwnedFd;
use std::sync::{Arc, TryLockError, mpsc};
use std::time::Duration;

#[test]
fn a_peer_that_receives_the_complete_end_cannot_claim_the_exit_or_append_a_call() {
    let (mut output, pipe) = io::pipe().unwrap();
    let session = Arc::new(Session {
        output: Mutex::new(File::from(OwnedFd::from(pipe))),
        program: Mutex::new(None),
        errors: Errors {
            stream: File::open("/dev/null").unwrap(),
            kept: Mutex::default(),
        },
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
        assert_eq!(end, Ok(LinkFrame::End(TurnEnd::EndTurn, b"{}".to_vec())));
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
    session.publish(publishing, b"\x02\x03\x00\x00\x00\x01{}", |status| {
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
    ] {
        assert_eq!(ended(ExitStatus::from_raw(raw), before), expected);
    }
}

#[test]
fn the_words_still_in_the_pipe_are_taken_while_another_process_holds_the_stream_open() {
    let (output, mut held) = io::pipe().unwrap();
    let bytes: Vec<u8> = (0..=250).cycle().take(5_000).collect();
    held.write_all(&bytes).unwrap();
    let errors = Errors {
        stream: File::from(OwnedFd::from(output)),
        kept: Mutex::default(),
    };
    assert_eq!(*errors.rest(), bytes[bytes.len() - WORDS_MAX..]);
}

/// `rest` stops at `PIPE_MAX` bytes and leaves the others, so a process left behind that writes on holds no link.
#[test]
fn the_read_behind_the_programs_end_stops_at_its_bound() {
    let errors = Errors {
        stream: File::open(std::env::current_exe().unwrap()).unwrap(),
        kept: Mutex::default(),
    };
    drop(errors.rest());
    assert!(errors.take(&mut errors.kept()), "bytes behind the bound");
}

#[test]
fn a_document_that_reads_as_no_byte_behind_its_observed_length_is_no_document() {
    assert_eq!(read_document(io::empty(), 1), None);
}
