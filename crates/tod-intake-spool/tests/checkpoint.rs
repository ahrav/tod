#[path = "support/scratch.rs"]
mod scratch;

use std::fs::OpenOptions;
use std::os::unix::fs::FileExt;
use std::path::Path;

use rusqlite::{Connection, OpenFlags};
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, MAX_BODY_LEN, Position, SourceId, Timestamp};
use tod_intake_spool::{FILE_NAME, IntakeSpool};

use scratch::Scratch;

const NOW: u64 = 1_790_000_000_000;

fn arrival(key: &str, length: usize) -> Arrival {
    Arrival::new(
        DeliveryKey::new(key).expect("a key"),
        EventKind::new("failure-bundle").expect("a kind"),
        Vec::new(),
        vec![key.as_bytes()[0]; length],
    )
}

#[test]
fn a_lost_write_of_a_checkpoint_loses_no_accepted_delivery() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "lost-checkpoint");
    let dir = case.spool("spool");
    drop(IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create"));
    let main = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join(FILE_NAME))
        .expect("open the main file");
    let bytes = |main: &std::fs::File| {
        let length = main.metadata().expect("the main file's length").len();
        let mut bytes = vec![0; usize::try_from(length).expect("a length")];
        main.read_exact_at(&mut bytes, 0)
            .expect("read the main file");
        bytes
    };
    let spool = IntakeSpool::open(&dir).expect("open");
    let source = SourceId::new("producer").expect("a source");
    let mut answered = Vec::new();
    let mut append = |spool: &IntakeSpool, arrival: Arrival| {
        let at = spool.append(&source, &arrival).expect("append");
        answered.push((at, arrival));
    };
    for key in ["a", "b"] {
        append(&spool, arrival(key, MAX_BODY_LEN));
    }
    let saved = bytes(&main);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let reader = Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open a reader");
    reader.execute_batch("BEGIN").expect("begin a read");
    let seen: i64 = reader
        .query_row("SELECT count(*) FROM delivery", [], |row| row.get(0))
        .expect("hold a snapshot");
    assert_eq!(
        seen, 2,
        "the reader's snapshot holds the first two deliveries"
    );
    let page: i64 = reader
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .expect("read the page size");
    let page = u64::try_from(page).expect("a page size");
    let frames = || {
        let log = std::fs::metadata(dir.join(format!("{FILE_NAME}-wal")))
            .expect("the log stands")
            .len();
        (log - 32) / (page + 24)
    };
    for key in ["c", "d"] {
        append(&spool, arrival(key, MAX_BODY_LEN));
    }
    let before = frames();
    assert!(
        before >= 1_000,
        "the log holds {before} frames, the threshold's at least, before the last large append"
    );
    append(&spool, arrival("e", MAX_BODY_LEN));
    let frames = frames();
    assert!(frames > 1_000, "the log holds {frames} frames, past 1,000");
    let kept = bytes(&main) == saved;
    // Restoring the saved main file simulates the loss of any checkpoint writes made during the read.
    main.write_all_at(&saved, 0)
        .expect("write the saved bytes back");
    main.set_len(u64::try_from(saved.len()).expect("a length"))
        .expect("cut the main file to the saved length");
    reader.execute_batch("COMMIT").expect("end the read");
    drop(reader);
    append(&spool, arrival("f", 64));
    let length = main.metadata().expect("the main file's length").len();
    let grown = length > u64::try_from(saved.len()).expect("a length");
    let reading = Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open a reading");
    let (busy, live, copied): (i64, i64, i64) = reading
        .query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .expect("read the log's live and copied frames");
    drop(reading);
    append(&spool, arrival("g", 64));
    drop(spool);
    let spool = IntakeSpool::open(&dir).expect("open again");
    let batch = spool
        .read(&source, Position::START, 16)
        .expect("read every accepted delivery");
    let arrivals: Vec<Arrival> = answered
        .iter()
        .map(|(_, arrival)| arrival.clone())
        .collect();
    assert_eq!(
        batch.arrivals(),
        arrivals,
        "every accepted delivery reads back"
    );
    let first = answered[0].0.get();
    for (offset, (at, _)) in (0..).zip(&answered) {
        assert_eq!(
            at.get(),
            first + offset,
            "the read returns each answered position in turn"
        );
    }
    assert_eq!(
        batch.position(),
        answered[answered.len() - 1].0,
        "the read ends at the last answer"
    );
    assert!(
        kept,
        "the main file's bytes stood as saved until the write-back"
    );
    assert!(
        grown,
        "the main file stands longer than the saved bytes behind the first small append"
    );
    assert_eq!(
        (busy, copied),
        (0, live),
        "the handle's own checkpoint behind the first small append copied every live frame of the log"
    );
    assert!(
        u64::try_from(live).is_ok_and(|live| live > frames),
        "the reading's {live} live frames hold the first small append behind the {frames} before it"
    );
    drop(spool);
    // The descriptor closes behind every connection, since its close drops the process's locks on the file.
    drop(main);
    case.remove();
}
