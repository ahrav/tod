//! This integration test links the crate's `cfg(not(test))` build, so `past_zeros` and `walk` call `rustix::fs::seek`.
#![cfg(target_os = "linux")]

#[path = "support/scratch.rs"]
mod scratch;

use std::fs::{self, File};
use std::os::unix::fs::FileExt;
use std::path::Path;

use tod_core::ports::intake::Arrival;
use tod_core::records::{DeliveryKey, EventKind, SourceId, Timestamp};
use tod_intake_spool::{IntakeSpool, OpenError};

use scratch::Scratch;

/// `rchar` counts the bytes the calling thread reads.
fn read_bytes() -> u64 {
    let io = fs::read_to_string("/proc/thread-self/io").expect("read the thread's counts");
    let count = io.lines().find_map(|line| line.strip_prefix("rchar: "));
    let count = count.expect("an rchar line");
    count.parse().expect("a count of bytes")
}

#[test]
fn an_open_passes_a_hole_of_4_gib_and_refuses_the_frames_behind_it() {
    const FRAME: usize = 24 + 4_096;
    const BEHIND: u64 = 32 + ((4 << 30) / FRAME as u64 + 1) * FRAME as u64;
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "holed-log");
    let made = case.spool("spool");
    let now = Timestamp::from_millis(1_790_000_000_000);
    drop(IntakeSpool::create(&made, now).expect("create"));
    let spool = IntakeSpool::open(&made).expect("open");
    let source = SourceId::new("producer").expect("a source");
    for key in ["a", "b"] {
        let key = DeliveryKey::new(key).expect("a key");
        let kind = EventKind::new("failure-bundle").expect("a kind");
        let arrival = Arrival::new(key, kind, Vec::new(), Vec::new());
        spool.append(&source, &arrival).expect("append");
    }
    let log = fs::read(made.join("spool.db-wal")).expect("read the log");
    let (header, frames) = log.split_at(32);
    let mut opened = |name: &str, header: &[u8], frames: &[u8]| {
        let dir = case.image(&made, 0, name);
        let log = File::options().write(true).open(dir.join("spool.db-wal"));
        let log = log.expect("open the log");
        log.set_len(4 << 30).expect("set the length");
        log.write_all_at(header, 0).expect("write the header");
        log.write_all_at(frames, BEHIND).expect("write the frames");
        if frames.is_empty() {
            let asked = rustix::fs::seek(&log, rustix::fs::SeekFrom::Data(0));
            let hole = Err(rustix::io::Errno::NXIO);
            assert_eq!(asked, hole, "the file system reports the log as a hole");
        }
        let before = read_bytes();
        let answer = IntakeSpool::open(&dir).map(drop);
        (answer, read_bytes() - before)
    };
    let (answer, read) = opened("hole", &[], &[]);
    assert_eq!(answer, Ok(()), "a log that is one hole");
    let few = 2_000_000..64 << 20;
    assert!(few.contains(&read), "the open read {read} bytes");
    let (answer, _) = opened("numbered", &[], &frames[..FRAME]);
    let refused = Err(OpenError::FirstBlockNotAsWritten);
    assert_eq!(answer, refused, "one frame behind a header of zeros");
    let (answer, _) = opened("commits", header, frames);
    let refused = Err(OpenError::CommitsBehindFailingFrame);
    assert_eq!(answer, refused, "two appends behind the log's own header");
    drop(spool);
    case.remove();
}
