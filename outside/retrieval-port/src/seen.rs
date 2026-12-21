use std::collections::BTreeMap;

use crate::flaw::Flaw;
use crate::provider::{Id, Item, Provider, Seen};

impl Provider {
    pub fn delete(&mut self, workspace: Id, source: &str, key: &str) {
        let workspace = self.place(workspace);
        self.writes += 1;
        if self.is(Flaw::ARecordBehindADeleteCountsAnew) {
            self.counts
                .remove(&(workspace, source.to_owned(), key.to_owned()));
        }
        let log = self.logs.entry((workspace, source.to_owned())).or_default();
        log.push((key.to_owned(), None));
    }

    pub fn hide(&mut self, workspace: Id, principal: Id, source: &str, key: &str) {
        let place = self.place(workspace);
        let at = self
            .logs
            .get(&(place, source.to_owned()))
            .map_or(0, Vec::len);
        let hidden = (place, principal, source.to_owned(), key.to_owned());
        self.hidden.entry(hidden).or_insert(at);
    }

    pub fn take_source(&mut self, workspace: Id, principal: Id, source: &str) {
        self.taken.insert((workspace, principal, source.to_owned()));
    }

    pub fn set_available(&mut self, up: bool) {
        self.up = up;
    }

    pub fn restart(&mut self) {
        self.epoch += 1;
        if self.is(Flaw::ARestartForgetsTheHides) {
            self.hidden.clear();
        }
        if self.is(Flaw::ARestartForgetsTheTakenSources) {
            self.taken.clear();
        }
    }

    pub fn fault(&mut self, workspace: Id, source: &str, fault: u8) {
        self.faults.insert((workspace, source.to_owned()), fault);
    }

    pub fn clear_faults(&mut self) {
        self.earlier = false;
        self.party = None;
        self.faults.clear();
        if self.is(Flaw::ClearLiftsTheTakenSources) {
            self.taken.clear();
        }
    }

    pub(crate) fn seen(&self, workspace: Id, principal: Id, source: &str, lagged: bool) -> Seen {
        let place = self.place(workspace);
        let empty = Vec::new();
        let log = self.logs.get(&(place, source.to_owned())).unwrap_or(&empty);
        let reads = |item: Option<&Item>| {
            item.filter(|item| item.readers.contains(&principal))
                .cloned()
        };
        let mut state: BTreeMap<String, Item> = BTreeMap::new();
        let (mut changes, mut last) = (0u64, None);
        for (index, (key, item)) in log.iter().enumerate() {
            let before = reads(state.get(key));
            match item {
                Some(item) => state.insert(key.clone(), item.clone()),
                None => state.remove(key),
            };
            let hidden = (place, principal, source.to_owned(), key.clone());
            let masked = self.hidden.get(&hidden).is_some_and(|at| index >= *at);
            let masked = masked && !self.is(Flaw::ALagCountsAWriteToAHiddenKey);
            let moved = !masked && before != reads(state.get(key));
            if moved || self.is(Flaw::AViewCountsEveryWrite) {
                changes += 1;
                last = Some(index);
            }
        }
        let shown = |key: &String, item: &Item| {
            let hidden = (place, principal, source.to_owned(), key.clone());
            let reader = item.readers.contains(&principal);
            reader && !self.hidden.contains_key(&hidden)
        };
        let mut now = state;
        now.retain(|key, item| shown(key, item));
        let Some(last) = last.filter(|_| lagged) else {
            let changes = changes.saturating_sub(u64::from(lagged));
            return Seen {
                items: now,
                view: format!("v{changes}"),
                behind: lagged,
            };
        };
        let mut old: BTreeMap<String, Item> = BTreeMap::new();
        for (key, item) in &log[..last] {
            match item {
                Some(item) => old.insert(key.clone(), item.clone()),
                None => old.remove(key),
            };
        }
        let kept = self.is(Flaw::ALagServesAKeyTheViewHides);
        old.retain(|key, item| {
            item.readers.contains(&principal) && (kept || now.contains_key(key))
        });
        Seen {
            items: old,
            view: format!("v{}", changes - 1),
            behind: true,
        }
    }
}

impl Provider {
    pub(crate) fn whole(&self, workspace: Id, source: &str) -> BTreeMap<String, Item> {
        let mut state = BTreeMap::new();
        let log = self.logs.get(&(self.place(workspace), source.to_owned()));
        for (key, item) in log.into_iter().flatten() {
            match item {
                Some(item) => state.insert(key.clone(), item.clone()),
                None => state.remove(key),
            };
        }
        state
    }
}
