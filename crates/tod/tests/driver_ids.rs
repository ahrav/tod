//! `burst::on_disk` and the recovery driver's ports keep the kernel clock at a fixed millisecond throughout each
//! run. Each id encodes the mint time in its leading 6 bytes, so every id of a run holds one mint time.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use tod::burst::{self, Workload};
use tod::recovery::drain_after_stop;
use tod::stores::Scratch;
use tod_core::ports::record_store::{Record, RecordKind, RecordStore};
use tod_core::ports::wiring::InMemoryPorts;

/// The caller supplies `ids` in arrival order.
fn falls(ids: &[[u8; 16]]) -> usize {
    ids.windows(2).filter(|pair| pair[1] < pair[0]).count()
}

fn mint_times(ids: &[[u8; 16]]) -> BTreeSet<[u8; 6]> {
    ids.iter()
        .map(|id| <[u8; 6]>::try_from(&id[..6]).expect("an id holds 16 bytes"))
        .collect()
}

#[test]
fn the_burst_driver_mints_every_event_at_one_millisecond() {
    let mut prefix = Workload::new(burst::SEED).expect("the workload builds at seed 0");
    prefix.deliveries.truncate(burst::SLOTS);
    let arrival: BTreeMap<String, usize> = prefix
        .deliveries
        .iter()
        .enumerate()
        .filter(|(_, delivery)| delivery.repeats.is_none())
        .map(|(slot, delivery)| (delivery.arrival.key().as_str().to_owned(), slot))
        .collect();
    assert_eq!(arrival.len(), burst::DISTINCT, "source 0's distinct keys");

    let run = Scratch::new(Path::new(env!("CARGO_TARGET_TMPDIR")), "driver-ids-burst")
        .expect("a new scratch directory");
    let dir = run.path().to_path_buf();
    let (reading, filled) =
        burst::on_disk(run, &prefix).expect("the prefix's take-in passes the checks");
    assert_eq!(reading.stored, burst::DISTINCT);

    let mut stored: Vec<(usize, [u8; 16], u64)> = {
        let stores = tod::stores::open(&dir.join("stores")).expect("the stores reopen");
        let events = stores
            .records
            .scan(RecordKind::Event)
            .expect("the events read");
        events
            .into_iter()
            .map(|row| {
                let Record::Event(event) = row.into_record() else {
                    panic!("an event scan returns events");
                };
                let slot = arrival[event.delivery_id.key().as_str()];
                (slot, event.id.to_bytes(), event.created_at.as_millis())
            })
            .collect()
    };
    burst::remove(&filled).expect("the case's files are removed by name");
    stored.sort_unstable();
    let ids: Vec<[u8; 16]> = stored.iter().map(|&(_, id, _)| id).collect();

    assert_eq!(ids.len(), burst::DISTINCT);
    assert_eq!(
        mint_times(&ids).len(),
        1,
        "every event id of the run holds one mint time"
    );
    assert!(
        stored.windows(2).all(|pair| pair[0].2 <= pair[1].2),
        "the store's clock stamps the events in arrival order"
    );
    let falls = falls(&ids);
    println!(
        "burst: {} events, {falls} neighbours in arrival order whose ids fall",
        ids.len()
    );
    assert!(
        falls * 3 > ids.len(),
        "more than a third of the events sort below the event that arrived before them: {falls}"
    );
}

#[test]
fn the_recovery_driver_mints_every_id_at_one_millisecond() {
    let family = InMemoryPorts::new(0);
    drain_after_stop(
        &|| family.worker().ports(),
        &|millis| family.record_store().advance(millis),
        &|source, arrival| {
            family.intake().push(source, arrival);
        },
    )
    .expect("the drain passes its checks");

    let rows = |kind| {
        family
            .record_store()
            .scan(kind)
            .expect("the in-memory scan reads")
    };
    let mut events = Vec::new();
    for row in rows(RecordKind::Event) {
        let Record::Event(event) = row.into_record() else {
            panic!("an event scan returns events");
        };
        let item = event.delivery_id.key().as_str().strip_prefix("item-");
        let item: usize = item
            .and_then(|n| n.parse().ok())
            .expect("a delivery of the driver is item-<n>");
        events.push((item, event.id.to_bytes()));
    }
    events.sort_unstable();
    let mut ids: Vec<[u8; 16]> = events.iter().map(|&(_, id)| id).collect();
    let falls = falls(&ids);
    println!(
        "recovery: {} events, {falls} neighbours in arrival order whose ids fall",
        ids.len()
    );
    assert!(
        falls * 3 > ids.len(),
        "more than a third of the events sort below the event that arrived before them: {falls}"
    );
    for row in rows(RecordKind::Task) {
        let Record::Task(task) = row.into_record() else {
            panic!("a task scan returns tasks");
        };
        ids.push(task.id.to_bytes());
    }
    assert_eq!(
        ids.len(),
        2 * tod::recovery::TASKS,
        "one event and one task for each delivery"
    );
    assert_eq!(
        mint_times(&ids),
        BTreeSet::from([[0; 6]]),
        "every event id and task id of the run holds the mint time 0"
    );
}
