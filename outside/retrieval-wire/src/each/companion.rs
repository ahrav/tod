use std::collections::BTreeSet;

use super::Each;
use super::lacks::of_sources;
use super::step::Attempt;
use crate::consumer::{Entry, FindEnd, Lack, Lacking, ReadEnd, Why};
use crate::step::{Evidence, Item, Need, Verdict};
use crate::wire::{Hit, Key, OWN, Revision, Source, Tick};
use crate::world::Link;

/// `FIRED[i]` names the rule whose counter is `By::fired[i]`.
pub const FIRED: [&str; 7] = [
    "an asked source that the binding does not grant",
    "a hit of a cover that is behind, left unread",
    "a refresh behind changed",
    "a refresh that answers changed again",
    "a key that reads missing",
    "a cancel while a Read is out",
    "a hit of a cover that is denied, unavailable or unreported, left unread",
];

/// `By` stores the settings and the rule counters of `Each::by_the_companion`.
#[derive(Debug, Clone, Default)]
pub struct By {
    pub(super) companion: bool,
    pub(super) keeps_at_denied: bool,
    pub(super) keeps_at_off: bool,
    pub(super) stood: Option<Revision>,
    /// `fired[i]` counts the times the rule `FIRED[i]` acted.
    pub fired: [u64; 7],
    pub records: super::records::Records,
}

/// `Lacks` holds gaps that are distinct by source and kind; each gap has `key: None`.
#[derive(Default)]
pub(super) struct Lacks(pub(super) Vec<Lack>);

impl Lacks {
    pub(super) fn put(&mut self, source: Source, why: Lacking) {
        let lack = Lack {
            source,
            key: None,
            why,
        };
        if !self.0.contains(&lack) {
            self.0.push(lack);
        }
    }
}

impl Each {
    /// `by_the_companion` selects one Find over the granted sources, one Read at a time and one refresh after `Changed`.
    pub fn by_the_companion(mut self) -> Self {
        self.by.companion = true;
        self
    }

    /// `keeping_at_denied` keeps the items of a source after a later Read of that source answers `Denied`.
    pub fn keeping_at_denied(mut self) -> Self {
        self.by.keeps_at_denied = true;
        self
    }

    /// `keeping_at_off` keeps the provider's items that were read before a cancel arrived while a Read was out.
    pub fn keeping_at_off(mut self) -> Self {
        self.by.keeps_at_off = true;
        self
    }

    pub(super) fn gather(&mut self, link: &mut dyn Link, need: &Need) -> Verdict {
        match self.gathered(link, need) {
            Some((evidence, lacks)) => self.conclude(need, evidence, lacks),
            None => Verdict::Cancelled,
        }
    }

    fn granted(&self, asked: &[Source]) -> Vec<Source> {
        let held = self.held.as_ref().map(|binding| &binding.scope.sources);
        let within = |source: &&Source| held.is_some_and(|sources| sources.contains(*source));
        asked.iter().filter(within).copied().collect()
    }

    fn gathered(&mut self, link: &mut dyn Link, need: &Need) -> Attempt {
        let granted = self.granted(&need.sources);
        let mut lacks = Lacks::default();
        let ungranted = |source: &&Source| !granted.contains(*source);
        for source in need.sources.iter().filter(ungranted) {
            lacks.put(*source, Lacking::Denied);
        }
        self.by.fired[0] += u64::from(!lacks.0.is_empty());
        if granted.is_empty() {
            return Some((Evidence::default(), lacks.0));
        }
        let found = match self.find(link, need.query, &granted, need.limit, need.wait) {
            FindEnd::Found(found) => found,
            FindEnd::Cancelled => return None,
            end => {
                let why = Self::lack_of_find(&end);
                granted.iter().for_each(|source| lacks.put(*source, why));
                return Some((Evidence::default(), lacks.0));
            }
        };
        let covers = of_sources(&granted, &found);
        if Self::repeats(&found.hits) {
            self.record.push(Entry::Rejected(Why::Twice));
            let every = granted.iter();
            every.for_each(|source| lacks.put(*source, Lacking::Rejected));
            return Some((Evidence::default(), lacks.0));
        }
        let bars = |lack: &Lack, source: Source| lack.source == source && lack.why != Lacking::Part;
        let usable = |hit: &Hit| !covers.iter().any(|lack| bars(lack, hit.source));
        let hits: Vec<Hit> = found.hits.iter().copied().filter(usable).collect();
        let stale =
            |lack: &Lack, hit: &Hit| lack.source == hit.source && lack.why == Lacking::Stale;
        let behind = |hit: &&Hit| covers.iter().any(|lack| stale(lack, hit));
        let unread: Vec<&Hit> = found.hits.iter().filter(|hit| !usable(hit)).collect();
        self.by.fired[1] += u64::from(unread.iter().any(behind));
        self.by.fired[6] += u64::from(unread.iter().any(|hit| !behind(hit)));
        for lack in &covers {
            lacks.put(lack.source, lack.why);
        }
        let items = self.used(link, &hits, &granted, need, &mut lacks);
        let (count, more) = (items.len(), found.cut);
        Some((Evidence { items, count, more }, lacks.0))
    }

    pub(super) fn repeats(hits: &[Hit]) -> bool {
        let slots: BTreeSet<(Source, Key)> = hits.iter().map(|hit| (hit.source, hit.key)).collect();
        slots.len() < hits.len()
    }

    fn used(
        &mut self,
        link: &mut dyn Link,
        hits: &[Hit],
        granted: &[Source],
        need: &Need,
        lacks: &mut Lacks,
    ) -> Vec<Item> {
        let mut items = Vec::new();
        let (mut denied, mut ended, mut off) = (BTreeSet::new(), false, false);
        for hit in hits {
            let (source, key) = (hit.source, hit.key);
            let asks = source != OWN;
            if asks && off {
                lacks.put(source, Lacking::SwitchedOff);
            }
            if asks && (off || ended || denied.contains(&source)) {
                continue;
            }
            let Some(end) = self.read_key(link, hit, need.wait) else {
                off = true;
                self.by.fired[5] += 1;
                lacks.put(source, Lacking::SwitchedOff);
                continue;
            };
            match end {
                ReadEnd::Content {
                    content,
                    revision,
                    provenance,
                } => items.push(Item {
                    source,
                    key,
                    revision,
                    content,
                    provenance,
                }),
                ReadEnd::Ended => {
                    ended = true;
                    let asked = granted.iter().filter(|source| **source != OWN);
                    asked.for_each(|source| lacks.put(*source, Lacking::Ended));
                }
                ReadEnd::Denied => {
                    denied.insert(source);
                    lacks.put(source, Lacking::Denied);
                }
                ReadEnd::Missing => {
                    self.by.fired[4] += 1;
                    lacks.put(source, Lacking::Missing);
                }
                ReadEnd::Changed => lacks.put(source, Lacking::Stale),
                end => lacks.put(source, Self::lack_of_read(&end)),
            }
        }
        if !self.by.keeps_at_denied {
            items.retain(|item: &Item| !denied.contains(&item.source));
        }
        if off && !self.by.keeps_at_off {
            items.retain(|item: &Item| item.source == OWN);
            let asked = granted.iter().filter(|source| **source != OWN);
            asked.for_each(|source| lacks.put(*source, Lacking::SwitchedOff));
        }
        items
    }

    fn read_key(&mut self, link: &mut dyn Link, hit: &Hit, wait: Tick) -> Option<ReadEnd> {
        match self.read_one(link, hit, wait)? {
            ReadEnd::Changed => self.refresh(link, hit, wait),
            end => Some(end),
        }
    }

    fn refresh(&mut self, link: &mut dyn Link, hit: &Hit, wait: Tick) -> Option<ReadEnd> {
        let Some(revision) = self.by.stood.take() else {
            return Some(ReadEnd::Changed);
        };
        self.by.fired[2] += 1;
        let end = self.read_one(link, &Hit { revision, ..*hit }, wait)?;
        self.by.fired[3] += u64::from(end == ReadEnd::Changed);
        Some(end)
    }
}
