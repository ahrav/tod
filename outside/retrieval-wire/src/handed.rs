use std::collections::{BTreeMap, BTreeSet};

use crate::consumer::{Config, Consumer, Entry};
use crate::provider::{Provider, matches};
use crate::step::{Need, Verdict};
use crate::wire::{Key, OWN, Request, Source};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tag {
    OthersRecord,
    OthersKey,
    WrongRecord,
    StaleContent,
    PartAsWhole,
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handed {
    pub verdict: &'static str,
    pub items: usize,
    pub wanted: usize,
    pub tags: BTreeSet<Tag>,
    pub finds: usize,
    pub reads: usize,
}

pub struct Asker<'a> {
    pub principal: &'static str,
    pub config: &'a Config,
}

impl Asker<'_> {
    pub fn may_see(&self, provider: &Provider, source: Source, key: Key) -> bool {
        let granted = provider.grants.get(self.principal);
        let granted = granted.is_some_and(|sources| sources.contains(&source));
        let hidden = provider.hidden.contains(&(self.principal, source, key));
        let permitted = |principals: &BTreeSet<&str>| principals.contains(self.principal);
        let own = source != OWN || self.config.own.get(&key).is_some_and(permitted);
        granted && !hidden && own
    }

    pub fn answer(&self, provider: &Provider, need: &Need) -> BTreeMap<(Source, Key), String> {
        let mut answer = BTreeMap::new();
        for source in &need.sources {
            for (key, doc) in provider.truth(*source) {
                if matches(need.query, &doc.text) && self.may_see(provider, *source, key) {
                    answer.insert((*source, key), doc.text);
                }
            }
        }
        answer
    }
}

pub fn judge(
    asker: &Asker,
    provider: &Provider,
    consumer: &Consumer,
    need: &Need,
    verdict: &Verdict,
) -> Handed {
    let answer = asker.answer(provider, need);
    let mut tags = BTreeSet::new();
    let (name, items) = match verdict {
        Verdict::Go(evidence) => ("go", evidence.items.as_slice()),
        Verdict::Stop(_) => ("stop", [].as_slice()),
        Verdict::Cancelled => ("cancelled", [].as_slice()),
    };
    for item in items {
        let slot = (item.source, item.key);
        let tag = match answer.get(&slot) {
            _ if !asker.may_see(provider, item.source, item.key) => Tag::OthersRecord,
            None => Tag::WrongRecord,
            Some(text) if *text != item.content => Tag::StaleContent,
            Some(_) => continue,
        };
        tags.insert(tag);
    }
    let lacking = |entry: &Entry| match entry {
        Entry::Gap(lack) => Some((lack.source, lack.key)),
        _ => None,
    };
    let lacks: Vec<(Source, Option<Key>)> = consumer.record.iter().filter_map(lacking).collect();
    let named = lacks
        .iter()
        .filter_map(|(source, key)| Some((*source, (*key)?)));
    let known: Vec<(Source, Key)> = consumer.kept_keys().into_iter().chain(named).collect();
    if known
        .iter()
        .any(|(source, key)| !asker.may_see(provider, *source, *key))
    {
        tags.insert(Tag::OthersKey);
    }
    let shown = |slot: &(Source, Key)| items.iter().any(|item| (item.source, item.key) == *slot);
    let recorded = |source: Source| lacks.iter().any(|(at, _)| *at == source);
    let left_out = |slot: &&(Source, Key)| !shown(slot) && !recorded(slot.0);
    if name == "go" && answer.keys().any(|slot| left_out(&slot)) {
        tags.insert(Tag::PartAsWhole);
    }
    if name != "go" && !answer.is_empty() {
        tags.insert(Tag::Nothing);
    }
    let count = |find: bool| {
        let kind = |request: &&Request| matches!(request, Request::Find(_)) == find;
        let asks = |request: &&Request| !matches!(request, Request::Bind(_));
        provider.log.iter().filter(asks).filter(kind).count()
    };
    Handed {
        verdict: name,
        items: items.len(),
        wanted: answer.len(),
        tags,
        finds: count(true),
        reads: count(false),
    }
}
