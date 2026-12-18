//! The index in memory: the rows of every kind in key order, and for each index entry the keys that hold it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Bound;

use tod_core::ports::record_store::{
    DueIndex, IndexEntry, PageLimit, PendingSummary, Record, RecordKind, Versioned,
};
use tod_core::records::{DeliveryId, FencingToken, Key, SourceId, TaskId, Timestamp};

use crate::broken;
use crate::mutant::Mutant;

/// The committed state one store value has replayed.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// The rows of each kind, at the place of the kind in `RecordKind::ALL`.
    rows: [BTreeMap<Key, Versioned>; RecordKind::ALL.len()],
    /// The keys of the records whose `index_entries` hold the entry.
    entries: HashMap<IndexEntry, BTreeSet<Key>>,
    /// The pairs of each time-ordered index, at the place `due_slot` gives.
    due: [BTreeSet<(Timestamp, Key)>; 2],
}

fn slot(kind: RecordKind) -> usize {
    usize::from(kind.code()) - 1
}

const fn due_slot(index: DueIndex) -> usize {
    match index {
        DueIndex::ClaimableFrom => 0,
        DueIndex::OpenWaitDeadline => 1,
    }
}

const fn due_of(entry: &IndexEntry) -> Option<(usize, Timestamp)> {
    match entry {
        IndexEntry::ClaimableFrom(at) => Some((due_slot(DueIndex::ClaimableFrom), *at)),
        IndexEntry::OpenWaitDeadline(at) => Some((due_slot(DueIndex::OpenWaitDeadline), *at)),
        _ => None,
    }
}

impl State {
    #[must_use]
    pub fn get(&self, key: &Key) -> Option<&Versioned> {
        self.rows[slot(key.kind())].get(key)
    }

    #[must_use]
    pub fn version(&self, key: &Key) -> Option<u64> {
        self.get(key).map(Versioned::version)
    }

    /// The fencing token the task's row holds, or `None` where no task row stands.
    #[must_use]
    pub fn token(&self, task: TaskId) -> Option<FencingToken> {
        match self.get(&Key::Task(task)).map(Versioned::record) {
            Some(Record::Task(row)) => Some(row.fencing_token),
            _ => None,
        }
    }

    pub fn scan(&self, kind: RecordKind) -> impl Iterator<Item = &Versioned> {
        self.rows[slot(kind)].values()
    }

    pub(crate) fn keys_of(&self, entry: &IndexEntry) -> Option<&BTreeSet<Key>> {
        self.entries.get(entry)
    }

    pub(crate) fn due(&self, index: DueIndex) -> &BTreeSet<(Timestamp, Key)> {
        &self.due[due_slot(index)]
    }

    /// Stores `record` at `version` under its key and moves the key from the entries of the row it replaces to
    /// the entries of `record`.
    pub fn put(&mut self, record: Record, version: u64, mutant: Option<Mutant>) {
        let key = record.key();
        let rows = &mut self.rows[slot(key.kind())];
        let old = rows
            .get(&key)
            .map(|row| broken::entries(mutant, row.record()));
        let new = broken::entries(mutant, &record);
        rows.insert(key.clone(), Versioned::new(record, version));
        if mutant == Some(Mutant::IndexKeepsOldEntries) {
            self.add(&key, new);
            return;
        }
        if mutant == Some(Mutant::IndexSetAtFirstPut) && old.is_some() {
            return;
        }
        for entry in old.into_iter().flatten() {
            if let Some((at, time)) = due_of(&entry) {
                self.due[at].remove(&(time, key.clone()));
            }
            if let Some(keys) = self.entries.get_mut(&entry) {
                keys.remove(&key);
                if keys.is_empty() {
                    self.entries.remove(&entry);
                }
            }
        }
        self.add(&key, new);
    }

    /// Files `record`'s key under `record`'s entries and stores no row.
    pub(crate) fn index_only(&mut self, record: &Record, mutant: Option<Mutant>) {
        self.add(&record.key(), broken::entries(mutant, record));
    }

    fn add(&mut self, key: &Key, entries: Vec<IndexEntry>) {
        for entry in entries {
            if let Some((at, time)) = due_of(&entry) {
                self.due[at].insert((time, key.clone()));
            }
            self.entries.entry(entry).or_default().insert(key.clone());
        }
    }

    fn rows_of<'a>(&'a self, keys: impl Iterator<Item = &'a Key>) -> Vec<Versioned> {
        keys.filter_map(|key| self.get(key)).cloned().collect()
    }

    #[must_use]
    pub fn event_by_delivery(&self, delivery: &DeliveryId) -> Option<Versioned> {
        let keys = self.entries.get(&IndexEntry::Delivery(delivery.clone()))?;
        self.get(keys.first()?).cloned()
    }

    /// `None` where the pending events of `source` give a count and a time that `PendingSummary::new` refuses.
    #[must_use]
    pub fn pending_event_summary(&self, source: &SourceId) -> Option<PendingSummary> {
        let keys = self.entries.get(&IndexEntry::PendingSource(source.clone()));
        let created = |key: &Key| match self.get(key).map(Versioned::record) {
            Some(Record::Event(event)) => Some(event.created_at),
            _ => None,
        };
        let count = keys.map_or(0, BTreeSet::len);
        let oldest = keys.into_iter().flatten().filter_map(created).min();
        PendingSummary::new(count, oldest)
    }

    #[must_use]
    pub fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Vec<Versioned> {
        let Some(keys) = self.entries.get(entry) else {
            return Vec::new();
        };
        let from = after.map_or(Bound::Unbounded, Bound::Excluded);
        let page = keys.range::<Key, _>((from, Bound::Unbounded));
        self.rows_of(page.take(limit.get()))
    }

    #[must_use]
    pub fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Vec<Versioned> {
        let from = after.map_or(Bound::Unbounded, Bound::Excluded);
        let pairs =
            self.due[due_slot(index)].range::<(Timestamp, Key), _>((from, Bound::Unbounded));
        let due = pairs.take_while(|(at, _)| *at <= through);
        self.rows_of(due.take(limit.get()).map(|(_, key)| key))
    }
}
