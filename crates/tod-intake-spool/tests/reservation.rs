use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fs::{self, File};
use std::path::Path;
use std::time::UNIX_EPOCH;

use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId, Timestamp};
use tod_intake_spool::{IntakeSpool, OpenError};

#[path = "support/scratch.rs"]
mod scratch;

thread_local! {
    static ARMED: Cell<usize> = const { Cell::new(0) };
    static REFUSED: Cell<u32> = const { Cell::new(0) };
}

struct RefusesOneSize;

// SAFETY: each method forwards to `System` with its caller's arguments, or `alloc` returns null, which its
// contract allows as a refusal.
unsafe impl GlobalAlloc for RefusesOneSize {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let armed = ARMED.try_with(Cell::get).unwrap_or(0);
        if armed != 0 && (layout.size(), layout.align()) == (armed, 1) {
            let _ = REFUSED.try_with(|refused| refused.set(refused.get() + 1));
            return std::ptr::null_mut();
        }
        // SAFETY: the caller upholds `alloc`'s contract for `layout`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `System.alloc` through `alloc` with this `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: RefusesOneSize = RefusesOneSize;

#[test]
fn a_first_open_that_cannot_reserve_the_logs_bytes_fails_at_the_logs_step_and_writes_nothing() {
    let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let mut case = scratch::Scratch::new(parent, "reservation");
    let dir = case.spool("spool");
    let now = Timestamp::from_millis(1_790_000_000_000);
    let producer = IntakeSpool::create(&dir, now).expect("create the spool");
    let source = SourceId::new("producer").expect("a source");
    let arrival = Arrival::new(
        DeliveryKey::new("a").expect("a key"),
        EventKind::new("failure-bundle").expect("a kind"),
        Vec::new(),
        vec![7; 100_000],
    );
    producer.append(&source, &arrival).expect("append");
    let log = fs::metadata(dir.join("spool.db-wal")).expect("the log's length");
    let dir = case.image(&dir, log.len(), "image");
    let log = dir.join("spool.db-wal");
    let before = fs::read(&log).expect("read the log");
    assert!(
        (100_000..8 << 20).contains(&before.len()),
        "the log holds the append and ends below 8 MiB: {}",
        before.len()
    );
    let writes = File::options().write(true).open(&log);
    writes
        .and_then(|log| log.set_modified(UNIX_EPOCH))
        .expect("set the log's time");

    ARMED.set(before.len());
    let opened = IntakeSpool::open(&dir).map(drop);
    ARMED.set(0);

    let failed = OpenError::Failed {
        step: "sync the spool's log",
        code: 0,
    };
    assert_eq!(
        (opened, REFUSED.get()),
        (Err(failed), 1),
        "the one refused request fails the open at the log's step with no system code"
    );
    let time = fs::metadata(&log).and_then(|found| found.modified());
    assert_eq!(time.ok(), Some(UNIX_EPOCH), "the log's time stands");
    assert!(
        fs::read(&log).expect("read the log") == before,
        "the log keeps its bytes"
    );

    let later = IntakeSpool::open(&dir).expect("the next open passes");
    let batch = later.read(&source, Position::START, 16).expect("read");
    assert_eq!(batch.arrivals(), [arrival], "the next open's deliveries");
    drop((later, producer));
    case.remove();
}
