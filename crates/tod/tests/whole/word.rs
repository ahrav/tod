use std::fs;
use std::path::Path;

use tod::serve::layout::{Layout, SPOOL};
use tod::serve::setup::source;
use tod::stores::{self, BLOBS, RECORDS, Stores};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::intake::Intake;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::records::{DeliveryId, Key, Position};
use tod_intake_spool::IntakeSpool;
use tod_store_sqlite::SqliteStore;

const RANGE: u64 = (1 << 20) - 1;
const ENGINE_REFUSED: i32 = 1;
const UNFIT: i32 = 2;
const PAYLOAD_ABSENT: i32 = 4;

fn engine_files(dir: &Path) -> usize {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".db"))
        .count()
}

/// A spool fits its record store when the cursor lies in `acked..=last` or at or below `base`, and each
/// delivery after `acked` through the cursor has an event.
fn fits(records: &SqliteStore, spool: &IntakeSpool) -> bool {
    let cursor = match records.get(&Key::SourceCursor(source())) {
        Ok(Some(row)) => match row.record() {
            Record::SourceCursor(cursor) => cursor.position.get(),
            _ => return false,
        },
        _ => return false,
    };
    let (Ok(acked), Ok(last)) = (spool.acked(&source()), spool.last(&source())) else {
        println!("word fit cursor={cursor} ends=unread");
        return false;
    };
    let (acked, last) = (acked.get(), last.get());
    let base = last & !RANGE;
    let placed = cursor <= last && (last & RANGE == 0 || cursor <= base || cursor >= acked);
    let between = cursor.saturating_sub(acked);
    let mut without = 0_usize;
    if placed && cursor > acked {
        let count = usize::try_from(between).unwrap_or(usize::MAX);
        let batch = Position::new(acked).map(|from| Intake::read(spool, &source(), from, count));
        let Some(Ok(batch)) = batch else {
            println!("word fit cursor={cursor} acked={acked} last={last} between={between} read=refused");
            return false;
        };
        without = batch
            .arrivals()
            .iter()
            .filter(|arrival| {
                let delivery = DeliveryId::new(source(), arrival.key().clone());
                !matches!(records.event_by_delivery(&delivery), Ok(Some(_)))
            })
            .count();
    }
    println!(
        "word fit cursor={cursor} acked={acked} last={last} placed={placed} between={between} without_event={without}"
    );
    placed && without == 0
}

fn payloads(opened: &Stores) -> bool {
    let Ok(rows) = opened.records.scan(RecordKind::Event) else {
        println!("word payloads scan=refused");
        return false;
    };
    let (mut events, mut absent, mut errors) = (0_u64, 0_u64, 0_u64);
    for row in &rows {
        if let Record::Event(event) = row.record() {
            events += 1;
            match opened.blobs.get(event.compartment, &event.payload_hash) {
                Ok(Some(_)) => {}
                Ok(None) => absent += 1,
                Err(_) => errors += 1,
            }
        }
    }
    println!("word payloads events={events} absent={absent} errors={errors}");
    absent == 0 && errors == 0
}

pub fn word(root: &Path) -> i32 {
    let layout = Layout::new(root).expect("the root resolves");
    let data = layout.data().to_path_buf();
    let count = |store: &str| engine_files(&data.join(store));
    println!(
        "word files records={} blobs={} spool={}",
        count(RECORDS),
        count(BLOBS),
        count(SPOOL)
    );
    let engine = crate::copy::check(root);
    let opened = stores::open(&data);
    let spool = IntakeSpool::open(&data.join(SPOOL));
    let said = |fault: Option<String>| fault.unwrap_or_else(|| "ok".to_owned());
    println!(
        "word adapters stores={} spool={}",
        said(opened.as_ref().err().map(|error| format!("{error:?}"))),
        said(spool.as_ref().err().map(|error| format!("{error:?}")))
    );
    let first = engine == 0 && opened.is_ok() && spool.is_ok();
    let (second, third) = match (&opened, &spool) {
        (Ok(opened), Ok(spool)) => (Some(fits(&opened.records, spool)), Some(payloads(opened))),
        _ => (None, None),
    };
    println!("word first={first} second={second:?} payloads={third:?}");
    let refused = |passed: bool, status: i32| if passed { 0 } else { status };
    refused(first, ENGINE_REFUSED)
        + refused(second == Some(true), UNFIT)
        + refused(third == Some(true), PAYLOAD_ABSENT)
}
