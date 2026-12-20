//! `survey` compares scan, key, indexed, and due queries across the in-memory and SQLite stores.

use std::collections::HashSet;
use std::fmt::Debug;

use tod_core::port_error::PortError;
use tod_core::ports::record_store::{
    DueIndex, Expect, IndexEntry, PAGE_BOUND, PageLimit, Record, RecordKind, RecordStore,
    Transaction, Versioned, index_entries,
};
use tod_core::records::{Key, Timestamp};

const PAGES: usize = 4_096;
const TIMES: usize = 6;

pub(super) const COUNTS: [&str; 5] = [
    "survey_reads",
    "survey_scan",
    "survey_records_due",
    "survey_pending_of",
    "survey_commits",
];

struct Pair<'a> {
    memory: &'a dyn RecordStore,
    sqlite: &'a dyn RecordStore,
    reads: u64,
    scans: u64,
    due: u64,
    pending: u64,
    commits: u64,
}

impl Pair<'_> {
    fn same<T: Debug + PartialEq>(
        &mut self,
        call: &dyn Fn() -> String,
        read: &dyn Fn(&dyn RecordStore) -> Result<T, PortError>,
    ) -> Result<T, String> {
        self.reads += 1;
        let (memory, sqlite) = (read(self.memory), read(self.sqlite));
        if memory != sqlite {
            return Err(format!(
                "{}; in-memory: {memory:?}; sqlite: {sqlite:?}",
                call()
            ));
        }
        memory.map_err(|error| format!("{}: both stores answer {error:?}", call()))
    }
}

fn limits() -> [PageLimit; 3] {
    [1, 2, PAGE_BOUND].map(|limit| PageLimit::new(limit).expect("a limit of one page"))
}

pub(super) fn survey(
    memory: &dyn RecordStore,
    sqlite: &dyn RecordStore,
) -> Result<[u64; 5], String> {
    let mut pair = Pair {
        memory,
        sqlite,
        reads: 0,
        scans: 0,
        due: 0,
        pending: 0,
        commits: 0,
    };
    let mut rows = Vec::new();
    for kind in RecordKind::ALL {
        pair.scans += 1;
        rows.extend(pair.same(&|| format!("scan {kind:?}"), &|store| store.scan(kind))?);
    }
    let keys: Vec<Key> = rows.iter().map(|row| row.record().key()).collect();
    let mut cursors: Vec<Key> = Vec::new();
    let mut samples: Vec<&Versioned> = Vec::new();
    for (at, key) in keys.iter().enumerate() {
        pair.same(&|| format!("get {key:?}"), &|store| store.get(key))?;
        let first = at == 0 || keys[at - 1].kind() != key.kind();
        let last = keys
            .get(at + 1)
            .is_none_or(|next| next.kind() != key.kind());
        if first || last {
            cursors.push(key.clone());
        }
        if first {
            samples.push(&rows[at]);
        }
    }
    let mut seen = HashSet::from([IndexEntry::Source]);
    let mut entries = vec![IndexEntry::Source];
    for row in &rows {
        let mut held = index_entries(row.record());
        match row.record() {
            Record::Task(task) => held.push(IndexEntry::OpenWaitTask(task.id)),
            Record::Wait(wait) => held.push(IndexEntry::PendingCorrelation(wait.correlation_id)),
            Record::SourceCursor(cursor) => {
                held.push(IndexEntry::PendingSource(cursor.source.clone()));
            }
            _ => {}
        }
        for entry in held {
            if seen.insert(entry.clone()) {
                entries.push(entry);
            }
        }
    }
    for entry in &entries {
        indexed(&mut pair, entry, &cursors)?;
    }
    for index in [DueIndex::ClaimableFrom, DueIndex::OpenWaitDeadline] {
        let times = rows.iter().filter_map(|row| index.time_of(row.record()));
        let mut times: Vec<Timestamp> = times.collect();
        times.sort_unstable();
        times.dedup();
        if times.len() > TIMES {
            times.drain(TIMES / 2..times.len() - TIMES / 2);
        }
        due(&mut pair, index, &times, &cursors)?;
    }
    refusals(&mut pair, &samples)?;
    Ok([pair.reads, pair.scans, pair.due, pair.pending, pair.commits])
}

fn refusals(pair: &mut Pair<'_>, samples: &[&Versioned]) -> Result<(), String> {
    for (at, row) in samples.iter().enumerate() {
        let (record, key) = (row.record(), row.record().key());
        let other = samples[(at + 1) % samples.len()].record().key();
        let held = Expect::Version(row.version());
        let above = Expect::Version(row.version().saturating_add(1));
        let put = |expect| Transaction::new().put(record.clone(), expect);
        let check = |key: &Key, expect| Transaction::new().check(key.clone(), expect);
        let mut refused = vec![
            check(&key, Expect::Absent),
            check(&key, above),
            put(Expect::Absent),
            put(above),
            put(Expect::Version(0)),
            put(held).put(record.clone(), held),
            check(&key, held).put(record.clone(), held),
            put(Expect::Absent).check(other.clone(), Expect::Absent),
            check(&other, Expect::Absent).check(key.clone(), Expect::Absent),
        ];
        if let (Record::Task(task), Some(wrong)) = (record, fenced(record)) {
            let fence = |token| Transaction::new().fence(task.id, token);
            refused.push(fence(wrong));
            refused.push(fence(wrong).check(key.clone(), Expect::Absent));
            refused.push(check(&other, Expect::Absent).fence(task.id, wrong));
            refused.push(fence(task.fencing_token).put(record.clone(), above));
        }
        for transaction in refused {
            pair.commits += 1;
            let memory = pair.memory.commit(transaction.clone());
            let sqlite = pair.sqlite.commit(transaction.clone());
            if memory != sqlite || memory.is_ok() {
                return Err(format!(
                    "commit {transaction:?}; in-memory: {memory:?}; sqlite: {sqlite:?}"
                ));
            }
        }
    }
    Ok(())
}

fn fenced(record: &Record) -> Option<tod_core::records::FencingToken> {
    match record {
        Record::Task(task) => task.fencing_token.successor(),
        _ => None,
    }
}

fn indexed(pair: &mut Pair<'_>, entry: &IndexEntry, cursors: &[Key]) -> Result<(), String> {
    for limit in limits() {
        let mut after: Option<Key> = None;
        for _ in 0..PAGES {
            let call = || format!("records_with {entry:?} {after:?} {limit:?}");
            let page = pair.same(&call, &|store| {
                store.records_with(entry, after.as_ref(), limit)
            })?;
            let Some(last) = page.last().filter(|_| page.len() == limit.get()) else {
                break;
            };
            after = Some(last.record().key());
        }
    }
    for cursor in cursors {
        let call = || format!("records_with {entry:?} {cursor:?} {:?}", PageLimit::MAX);
        pair.same(&call, &|store| {
            store.records_with(entry, Some(cursor), PageLimit::MAX)
        })?;
    }
    match entry {
        IndexEntry::Delivery(delivery) => {
            let call = || format!("event_by_delivery {delivery:?}");
            pair.same(&call, &|store| store.event_by_delivery(delivery))?;
        }
        IndexEntry::PendingSource(source) => {
            let call = || format!("pending_event_summary {source:?}");
            pair.same(&call, &|store| store.pending_event_summary(source))?;
            for limit in limits() {
                let mut after = None;
                for _ in 0..PAGES {
                    let call = || format!("pending_of {source:?} {after:?} {limit:?}");
                    pair.pending += 1;
                    let page = pair.same(&call, &|store| store.pending_of(source, after, limit))?;
                    let Some(last) = page.last().filter(|_| page.len() == limit.get()) else {
                        break;
                    };
                    after = Some(last.id);
                }
            }
        }
        IndexEntry::PendingCorrelation(correlation) => {
            for limit in limits() {
                let mut after = None;
                for _ in 0..PAGES {
                    let call = || {
                        format!("pending_events_by_correlation {correlation:?} {after:?} {limit:?}")
                    };
                    let page = pair.same(&call, &|store| {
                        store.pending_events_by_correlation(*correlation, after, limit)
                    })?;
                    let last = page.last().filter(|_| page.len() == limit.get());
                    let Some(Record::Event(last)) = last.map(|row| row.record()) else {
                        break;
                    };
                    after = Some(last.id);
                }
            }
        }
        IndexEntry::OpenWaitTask(task) => {
            for limit in limits() {
                let mut after = None;
                for _ in 0..PAGES {
                    let call = || format!("open_waits_of_task {task:?} {after:?} {limit:?}");
                    let page = pair.same(&call, &|store| {
                        store.open_waits_of_task(*task, after, limit)
                    })?;
                    let last = page.last().filter(|_| page.len() == limit.get());
                    let Some(Record::Wait(last)) = last.map(|row| row.record()) else {
                        break;
                    };
                    after = Some(last.correlation_id);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn due(
    pair: &mut Pair<'_>,
    index: DueIndex,
    times: &[Timestamp],
    cursors: &[Key],
) -> Result<(), String> {
    let ends = [Timestamp::from_millis(0), Timestamp::from_millis(u64::MAX)];
    for through in ends.iter().chain(times).copied() {
        for limit in limits() {
            let mut after: Option<(Timestamp, Key)> = None;
            for _ in 0..PAGES {
                let call = || format!("records_due {index:?} {through:?} {after:?} {limit:?}");
                pair.due += 1;
                let page = pair.same(&call, &|store| {
                    store.records_due(index, through, after.as_ref(), limit)
                })?;
                let Some(last) = page.last().filter(|_| page.len() == limit.get()) else {
                    break;
                };
                let at = index.time_of(last.record());
                let at = at.ok_or_else(|| format!("{}: a row holds no time", call()))?;
                after = Some((at, last.record().key()));
            }
        }
    }
    let through = ends[1];
    for at in times {
        for cursor in cursors {
            let after = (*at, cursor.clone());
            let call = || format!("records_due {index:?} {through:?} {after:?} 2");
            pair.due += 1;
            pair.same(&call, &|store| {
                store.records_due(index, through, Some(&after), limits()[1])
            })?;
        }
    }
    Ok(())
}
