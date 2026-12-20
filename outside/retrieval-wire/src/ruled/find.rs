use std::collections::BTreeSet;

use super::{Ruled, Waited};
use crate::consumer::{Entry, FindEnd, Found, Why};
use crate::wire::{Cause, Find, FindReply, Hit, Key, OWN, Operation, Reply, Request, Source, Tick};
use crate::world::Link;

impl Ruled {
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
        let asked: BTreeSet<Source> = sources.iter().copied().collect();
        let candidates = self.candidates(binding.scope.principal);
        let deadline = link.now() + wait;
        let Some(id) = self.mint() else {
            return self.reject(Why::Clock);
        };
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
        match self.await_reply(link, id, binding.id, deadline) {
            Waited::Reply(Reply::Find(reply)) if Self::states_end(&reply) => FindEnd::Ended,
            Waited::Reply(Reply::Find(reply)) => self.accept(reply, &asked, &candidates, limit),
            Waited::Reply(_) => self.reject(Why::Kind),
            Waited::Cancelled => FindEnd::Cancelled,
            Waited::NoReply => FindEnd::NoReply,
        }
    }

    fn candidates(&self, principal: &'static str) -> BTreeSet<Key> {
        let permitted = |(key, principals): (&Key, &BTreeSet<&'static str>)| {
            principals.contains(principal).then_some(*key)
        };
        self.config.own.iter().filter_map(permitted).collect()
    }

    fn states_end(reply: &FindReply) -> bool {
        reply.gaps.iter().any(|gap| gap.cause == Cause::Ended)
    }

    fn reject(&mut self, why: Why) -> FindEnd {
        self.record.push(Entry::Rejected(why));
        FindEnd::Rejected(why)
    }

    fn misfit(
        reply: &FindReply,
        asked: &BTreeSet<Source>,
        candidates: &BTreeSet<Key>,
        limit: usize,
    ) -> Option<Why> {
        let unasked = |hit: &Hit| !asked.contains(&hit.source);
        let unoffered = |hit: &Hit| hit.source == OWN && !candidates.contains(&hit.key);
        if reply.hits.len() > limit {
            return Some(Why::OverLimit);
        }
        if reply.hits.iter().any(unasked) {
            return Some(Why::UnaskedSource);
        }
        reply.hits.iter().any(unoffered).then_some(Why::Unoffered)
    }

    fn accept(
        &mut self,
        reply: FindReply,
        asked: &BTreeSet<Source>,
        candidates: &BTreeSet<Key>,
        limit: usize,
    ) -> FindEnd {
        if let Some(why) = Self::misfit(&reply, asked, candidates, limit) {
            return self.reject(why);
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
        let unreported = |source: &&Source| !sources.contains_key(*source);
        let unreported = asked.iter().filter(unreported).copied().collect();
        self.keep(&hits);
        FindEnd::Found(Found {
            hits,
            sources,
            gaps,
            unreported,
            cut,
        })
    }

    fn keep(&mut self, hits: &[Hit]) {
        for hit in hits {
            self.seen.insert((hit.source, hit.key), hit.revision);
        }
    }
}
