use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;

use rusqlite::types::Value;
use rusqlite::{Connection, OpenFlags};
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{Event, Serves, Task, Timestamp, TraceEntry, decode};
use tod_store_sqlite::{FILE_NAME, HostClock, SqliteStore};

// `EVENT_PLAIN` and `TRACE_ENTRY_FULL` match the corresponding `LEVEL_1_GOLDENS` entries in
// `crates/tod-core/src/records/form/tests.rs`.
pub const EVENT_PLAIN: &str = "\
    014576656e7420696420303030303030350263690572756e2d37000c6275696c642e6661696c656410111213141516171819\
    1a1b1c1d1e1f202122232425262728292a2b2c2d2e2f00000053636f70652069642030303030303031436f6d706172746d65\
    6e742030303033c80101";
pub const TRACE_ENTRY_FULL: &str = "\
    01547261636520696420303030303030395461736b20696420303030303030303652756e2069642030303030303030313007\
    7265717565737401076d6f64656c2d32010762726965662d3301076d61696c3a3432606162636465666768696a6b6c6d6e6f\
    707172737475767778797a7b7c7d7e7f0753636f70652069642030303030303031436f6d706172746d656e742030303033c8\
    0101";

pub const CREATED_AT: u64 = 1_700_000_000_000;

pub fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

pub fn clock() -> HostClock {
    Arc::new(|| Timestamp::from_millis(CREATED_AT))
}

pub struct Fixture {
    pub event: Event,
    pub entry: TraceEntry,
    pub task: Task,
    pub event_body: Vec<u8>,
    pub entry_body: Vec<u8>,
}

impl Fixture {
    pub fn records(&self) -> [Record; 3] {
        [
            Record::Event(self.event.clone()),
            Record::TraceEntry(self.entry.clone()),
            Record::Task(self.task.clone()),
        ]
    }
}

pub fn decoded() -> Fixture {
    let event_body = hex(EVENT_PLAIN);
    let entry_body = hex(TRACE_ENTRY_FULL);
    let Ok(Record::Event(event)) = decode(RecordKind::Event, &event_body) else {
        panic!("the plain level 1 event golden decodes");
    };
    let Ok(Record::TraceEntry(entry)) = decode(RecordKind::TraceEntry, &entry_body) else {
        panic!("the full level 1 trace entry golden decodes");
    };
    let task = Task::new(
        entry.task,
        Serves::Goal,
        entry.scope,
        entry.compartment,
        entry.created_at,
    );
    Fixture {
        event,
        entry,
        task,
        event_body,
        entry_body,
    }
}

pub fn build(dir: &Path) -> Fixture {
    let fixture = decoded();
    let store = SqliteStore::create(dir, clock()).expect("create the store");
    // `SQLITE_OPEN_NOFOLLOW` rejects symbolic links in any path component, so the test canonicalizes `dir` before
    // reopening the file.
    let resolved = fs::canonicalize(dir).expect("resolve the store directory");
    let path = resolved.join(FILE_NAME);
    let identity = || {
        let found = fs::symlink_metadata(&path).expect("read the store file's metadata");
        (found.dev(), found.ino(), found.nlink())
    };
    let made = identity();
    assert_eq!(made.2, 1, "the store file `create` made has one link");
    let transaction = fixture
        .records()
        .into_iter()
        .fold(Transaction::new(), |transaction, record| {
            transaction.put(record, Expect::Absent)
        });
    store.commit(transaction).expect("commit the three records");
    drop(store);
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut connection = Connection::open_with_flags(&path, flags).expect("open the store file");
    assert_eq!(
        identity(),
        made,
        "the store file's name holds the file `create` made, with one link"
    );
    let lowering = connection.transaction().expect("begin the lowering");
    for (kind, key, body) in [
        (
            RecordKind::Event,
            fixture.event.id.to_bytes(),
            &fixture.event_body,
        ),
        (
            RecordKind::TraceEntry,
            fixture.entry.id.to_bytes(),
            &fixture.entry_body,
        ),
    ] {
        let changed = lowering
            .execute(
                "UPDATE record SET body = ?1 WHERE kind = ?2 AND key = ?3",
                (body, kind.code(), key.as_slice()),
            )
            .expect("set a body cell");
        assert_eq!(changed, 1, "{kind:?}");
    }
    lowering
        .execute_batch("UPDATE meta SET form_level = 1")
        .expect("set the form level");
    lowering.commit().expect("commit the lowering");
    connection.close().expect("close the store file");
    fixture
}

pub fn cells(connection: &Connection) -> Vec<Vec<Value>> {
    let mut statement = connection
        .prepare("SELECT * FROM record ORDER BY kind, key")
        .expect("prepare the scan");
    let width = statement.column_count();
    let rows = statement
        .query_map([], |row| (0..width).map(|at| row.get(at)).collect())
        .expect("scan the record table");
    rows.collect::<Result<_, _>>().expect("read every cell")
}

pub fn form_level(connection: &Connection) -> i64 {
    meta(connection)[2]
}

pub fn meta(connection: &Connection) -> [i64; 4] {
    connection
        .query_row(
            "SELECT id, layout, form_level, clock_mark FROM meta",
            [],
            |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
        )
        .expect("read the meta row")
}
