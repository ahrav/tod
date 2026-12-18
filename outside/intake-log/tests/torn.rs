//! A frame cut short at the file's end, as a writer that died in its write leaves it, and a damaged frame
//! inside the file.

use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};

use intake_log::frame::push_frame;
use intake_log::scratch::Scratch;
use intake_log::{Durability, IntakeLog, OpenError};
use tod_core::port_error::PortErrorKind;
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId};

fn arrival(n: u8) -> Arrival {
    Arrival::new(
        DeliveryKey::new(&format!("key-{n}")).expect("a valid key"),
        EventKind::new("case").expect("a valid label"),
        Vec::new(),
        vec![n; 40],
    )
}

fn source() -> SourceId {
    SourceId::new("torn").expect("a valid source")
}

/// A log of three deliveries with the first `cut` bytes of a fourth frame behind them, and its length before
/// those bytes.
fn cut_log(scratch: &Scratch, cut: usize) -> (IntakeLog, u64) {
    let log = IntakeLog::create(&scratch.log(), 0, Durability::Unsynced).expect("a new log");
    for n in 1..=3 {
        log.push(&source(), arrival(n)).expect("push answers");
    }
    let whole = fs::metadata(scratch.log()).expect("the log").len();
    let frame = push_frame(&source(), &arrival(4)).expect("a frame");
    let mut file = OpenOptions::new()
        .append(true)
        .open(scratch.log())
        .expect("the log");
    file.write_all(&frame[..cut]).expect("the cut frame");
    (log, whole)
}

fn read_all(log: &IntakeLog) -> Vec<Arrival> {
    let batch = log
        .read(&source(), Position::START, 8)
        .expect("read answers");
    batch.arrivals().to_vec()
}

#[test]
fn an_open_removes_a_cut_frame() {
    for cut in [1, 3, 4, 20, 60] {
        let scratch = Scratch::new("torn-open");
        let (first, whole) = cut_log(&scratch, cut);
        drop(first);
        let log = IntakeLog::open(&scratch.log(), Durability::Unsynced).expect("the log opens");
        assert_eq!(read_all(&log), (1..=3).map(arrival).collect::<Vec<_>>());
        assert_eq!(fs::metadata(scratch.log()).expect("the log").len(), whole);
        let fourth = log.push(&source(), arrival(4)).expect("push answers");
        assert_eq!(
            fourth.get(),
            4,
            "the push takes the position behind the whole frames"
        );
    }
}

#[test]
fn a_reader_leaves_a_cut_frame_and_the_next_writer_removes_it() {
    let scratch = Scratch::new("torn-live");
    let (log, whole) = cut_log(&scratch, 20);
    assert_eq!(read_all(&log), (1..=3).map(arrival).collect::<Vec<_>>());
    assert_eq!(
        fs::metadata(scratch.log()).expect("the log").len(),
        whole + 20,
        "a read leaves the cut frame in the file"
    );
    let fourth = log.push(&source(), arrival(4)).expect("push answers");
    assert_eq!(fourth.get(), 4);
    let reopened = IntakeLog::open(&scratch.log(), Durability::Unsynced).expect("the log opens");
    assert_eq!(
        read_all(&reopened),
        (1..=4).map(arrival).collect::<Vec<_>>()
    );
}

/// A handle that stands at the first of three frames meets a changed byte in the second: its read answers
/// `Unavailable` and changes nothing, and with the byte put back it reads the three deliveries.
#[test]
fn a_damaged_frame_fails_a_read_and_changes_nothing() {
    let scratch = Scratch::new("torn-damage");
    let writer = IntakeLog::create(&scratch.log(), 0, Durability::Unsynced).expect("a new log");
    writer.push(&source(), arrival(1)).expect("push answers");
    let reader = writer.handle().expect("a further handle");
    reader
        .ack(&source(), Position::new(1).expect("a position"))
        .expect("ack answers");
    let before = fs::metadata(scratch.log()).expect("the log").len();
    for n in 2..=3 {
        writer.push(&source(), arrival(n)).expect("push answers");
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(scratch.log())
        .expect("the log");
    let at = SeekFrom::Start(before + 30);
    let mut byte = [0];
    file.seek(at)
        .and_then(|_| file.read_exact(&mut byte))
        .expect("a byte of the second frame");
    file.seek(at)
        .and_then(|_| file.write_all(&[byte[0] ^ 0xff]))
        .expect("the changed byte");
    for _ in 0..2 {
        assert_eq!(
            reader
                .read(&source(), Position::START, 8)
                .map_err(|error| error.kind()),
            Err(PortErrorKind::Unavailable),
            "a read over a damaged frame fails"
        );
    }
    assert!(
        matches!(
            IntakeLog::open(&scratch.log(), Durability::Unsynced),
            Err(OpenError::NotALog(_))
        ),
        "an open over a damaged frame gives no handle"
    );
    file.seek(at)
        .and_then(|_| file.write_all(&byte))
        .expect("the byte put back");
    assert_eq!(read_all(&reader), (2..=3).map(arrival).collect::<Vec<_>>());
    assert_eq!(reader.acked(&source()).expect("acked answers").get(), 1);
}
