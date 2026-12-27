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
    session.publish(publishing, TurnEnd::EndTurn, b"{}", |status| {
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
fn a_document_that_reads_as_no_byte_behind_its_observed_length_is_no_document() {
    assert_eq!(read_document(io::empty(), 1), None);
}
