use std::collections::{BTreeMap, BTreeSet};

use super::{Consumer, Entry, Waited, Why};
use crate::flaw::Flaw;
use crate::wire::{
    Cause, Coverage, Find, FindReply, Freshness, Gap, Hit, Key, OWN, Operation, Reply, Request,
    Source, SourceReport, Tick,
};
use crate::world::Link;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub hits: Vec<Hit>,
    pub sources: BTreeMap<Source, SourceReport>,
    pub gaps: Vec<Gap>,
    pub unreported: BTreeSet<Source>,
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindEnd {
    Found(Found),
    NoReply,
    Cancelled,
    Rejected(Why),
    Unbound,
    Ended,
}

impl Consumer {
    pub fn find(
        &mut self,
        link: &mut dyn Link,
        query: &'static str,
        sources: &[Source],
        limit: usize,
        wait: Tick,
    ) -> FindEnd {
        let Some(binding) = self.held.clone() else {
            return FindEnd::Unbound;
        };
        if !binding.scope.operations.contains(&Operation::Find) {
            return FindEnd::Unbound;
        }
        if self.picks.ends_by_clock && self.past_end(link) {
            return FindEnd::Ended;
        }
        let asked: BTreeSet<Source> = sources.iter().copied().collect();
        let every = self.flaw == Flaw::OffersEveryOwnRecord;
        let acts_for = self.acts_for;
        let permitted = |(key, principals): (&Key, &BTreeSet<&'static str>)| {
            (every || principals.contains(acts_for)).then_some(*key)
        };
        let candidates: BTreeSet<Key> = self.config.own.iter().filter_map(permitted).collect();
        let Some(id) = self.next_id(binding.id, link.now()) else {
            return self.reject(Why::Clock);
        };
        let deadline = link.now() + wait;
        let find = Find {
            binding: binding.id,
            id,
            query,
            sources: asked.clone(),
            candidates: candidates.clone(),
            limit,
            deadline,
        };
        link.send(Request::Find(find));
        let ended = |reply: &FindReply| reply.gaps.iter().any(|gap| gap.cause == Cause::Ended);
        match self.await_reply(link, id, binding.id, deadline) {
            Waited::Reply(Reply::Find(reply)) if ended(&reply) => FindEnd::Ended,
            Waited::Reply(Reply::Find(reply)) => self.accept(reply, &asked, &candidates, limit),
            Waited::Reply(_) => self.reject(Why::Kind),
            Waited::Cancelled => FindEnd::Cancelled,
            Waited::NoReply => FindEnd::NoReply,
        }
    }

    fn reject(&mut self, why: Why) -> FindEnd {
        self.record.push(Entry::Rejected(why));
        FindEnd::Rejected(why)
    }

    fn accept(
        &mut self,
        reply: FindReply,
        asked: &BTreeSet<Source>,
        candidates: &BTreeSet<Key>,
        limit: usize,
    ) -> FindEnd {
        let unasked = |hit: &Hit| !asked.contains(&hit.source);
        let unoffered = |hit: &Hit| hit.source == OWN && !candidates.contains(&hit.key);
        if reply.hits.len() > limit && self.flaw != Flaw::OverLimit {
            return self.reject(Why::OverLimit);
        }
        if reply.hits.iter().any(unasked) && self.flaw != Flaw::UnaskedSource {
            return self.reject(Why::UnaskedSource);
        }
        if reply.hits.iter().any(unoffered) {
            return self.reject(Why::Unoffered);
        }
        let FindReply {
            hits,
            mut sources,
            mut gaps,
            cut,
            ..
        } = reply;
        sources.retain(|source, _| asked.contains(source));
        gaps.retain(|gap| asked.contains(&gap.source));
        let reported = |source: &&Source| !sources.contains_key(*source);
        let mut unreported: BTreeSet<Source> = asked.iter().filter(reported).copied().collect();
        for report in sources.values_mut() {
            let coverage = match (self.flaw, report.coverage) {
                (Flaw::PartAsWhole, Coverage::Part) => Coverage::Whole,
                (Flaw::GapAsWhole, Coverage::None) => Coverage::Whole,
                (_, coverage) => coverage,
            };
            let freshness = match (self.flaw, report.freshness) {
                (Flaw::StaleAsFresh, Some(Freshness::Behind)) => Some(Freshness::Current),
                (_, freshness) => freshness,
            };
            *report = SourceReport {
                coverage,
                freshness,
            };
        }
        let keeps = self.picks.every_gap_lacks;
        let lacking = |report: &SourceReport| report.coverage != Coverage::Whole;
        gaps.retain(|gap| keeps || sources.get(&gap.source).is_none_or(lacking));
        if self.flaw == Flaw::UnreportedAsWhole || self.picks.unreported_is_whole {
            unreported.clear();
        }
        for hit in &hits {
            let slot = self.slot(hit.source, hit.key);
            self.seen.insert(slot, hit.revision);
        }
        FindEnd::Found(Found {
            hits,
            sources,
            gaps,
            unreported,
            cut,
        })
    }
}
