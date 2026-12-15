//! Hosts identify an `append` refusal at the used-page limit by comparing the error detail with
//! `tod_intake_spool::FILE_FULL`.

#[path = "support/scratch.rs"]
mod scratch;

use std::fs::{File, OpenOptions};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

use rusqlite::{Connection, OpenFlags};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::intake::{Arrival, Intake};
use tod_core::records::{DeliveryKey, EventKind, Position, SourceId, Timestamp};
use tod_intake_spool::{FILE_NAME, IntakeSpool};

use scratch::Scratch;

const NOW: u64 = 1_790_000_000_000;
/// The budget of an append: 2^22 used pages.
const BUDGET: u32 = 1 << 22;

fn arrival(key: &str) -> Arrival {
    Arrival::new(
        DeliveryKey::new(key).expect("a key"),
        EventKind::new("failure-bundle").expect("a kind"),
        Vec::new(),
        key.as_bytes().to_vec(),
    )
}

/// `Sparse` attempts to truncate the main file even during unwinding and ignores truncation errors.
struct Sparse(File);

impl Drop for Sparse {
    fn drop(&mut self) {
        drop(self.0.set_len(0));
    }
}

impl Sparse {
    fn allocated(&self) -> u64 {
        self.0.metadata().expect("read the metadata").blocks() * 512
    }

    /// The test requires sparse-file support: each extension may allocate at most 1 MiB of additional disk
    /// space.
    fn lengthen(&self, length: u64) {
        let before = self.allocated();
        self.0.set_len(length).expect("lengthen the main file");
        let after = self.allocated();
        assert!(
            after <= before + (1 << 20),
            "the file system gave the sparse length {after} allocated bytes; the case needs a file system that keeps holes"
        );
    }

    /// With the spool closed, `plant` matches the header page count to the file length so SQLite sees `pages`
    /// logical pages.
    fn plant(&self, pages: u32) {
        let mut size = [0; 2];
        self.0
            .read_exact_at(&mut size, 16)
            .expect("read the header's page size");
        let page = match u16::from_be_bytes(size) {
            1 => 65_536,
            size => u64::from(size),
        };
        let length = self.0.metadata().expect("read the metadata").len();
        self.lengthen(length + (64 << 20));
        self.0
            .write_all_at(&pages.to_be_bytes(), 28)
            .expect("write the header's page count");
        self.lengthen(u64::from(pages) * page);
    }
}

fn counts(dir: &Path) -> (i64, i64) {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let reading = Connection::open_with_flags(dir.join(FILE_NAME), flags).expect("open a reading");
    let number = |sql| reading.query_row(sql, [], |row| row.get(0)).expect("read");
    (number("PRAGMA page_count"), number("PRAGMA freelist_count"))
}

#[test]
fn an_append_at_the_budget_answers_the_public_file_full() {
    let mut case = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "public-file-full");
    let dir = case.spool("spool");
    let source = SourceId::new("producer").expect("a source");
    let spool = IntakeSpool::create(&dir, Timestamp::from_millis(NOW)).expect("create");
    let first = spool.append(&source, &arrival("a")).expect("append");
    drop(spool);
    let main = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dir.join(FILE_NAME))
        .expect("open the main file");
    let main = Sparse(main);

    main.plant(BUDGET - 1);
    assert_eq!(
        counts(&dir),
        (i64::from(BUDGET) - 1, 0),
        "the engine reads one used page under the budget"
    );
    let spool = IntakeSpool::open(&dir).expect("open one page under the budget");
    let second = Position::new(first.get() + 1).expect("a position");
    assert_eq!(
        spool.append(&source, &arrival("b")),
        Ok(second),
        "an append one used page under the budget"
    );
    drop(spool);

    main.plant(BUDGET);
    assert_eq!(
        counts(&dir),
        (i64::from(BUDGET), 0),
        "the engine reads the budget's used pages"
    );
    let spool = IntakeSpool::open(&dir).expect("open at the budget");
    assert_eq!(
        spool.append(&source, &arrival("c")),
        Err(PortError::new(
            PortErrorKind::Unavailable,
            tod_intake_spool::FILE_FULL
        )),
        "an append at the budget"
    );
    assert_eq!(spool.last(&source), Ok(second), "no position issued");
    let batch = spool
        .read(&source, Position::START, 4)
        .expect("read on the refused handle");
    assert_eq!(
        batch.arrivals(),
        [arrival("a"), arrival("b")],
        "the stored deliveries read on the refused handle"
    );
    drop(spool);
    // The descriptor closes behind every connection, since its close drops the process's locks on the file.
    drop(main);
    case.remove();
}
