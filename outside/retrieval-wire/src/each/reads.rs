use super::{Each, Waited};
use crate::consumer::{Entry, ReadEnd, Why};
use crate::wire::{
    Binding, Hit, Key, OWN, Provenance, Read, ReadOutcome, Reply, Request, RequestId, Revision,
    Source, Tick,
};
use crate::world::{Event, Link};

pub const IN_FLIGHT: usize = 2;

struct Asked {
    at: usize,
    id: RequestId,
    expected: Revision,
}

impl Each {
    pub(super) fn read_all(
        &mut self,
        link: &mut dyn Link,
        hits: &[Hit],
        wait: Tick,
    ) -> Option<Vec<ReadEnd>> {
        let mut ends = Vec::with_capacity(hits.len());
        for group in hits.chunks(IN_FLIGHT) {
            let lost = Self::lost(hits, &ends);
            ends.extend(self.read_group(link, group, &lost, wait)?);
            if ends.contains(&ReadEnd::Ended) {
                break;
            }
        }
        Some(ends)
    }

    fn read_group(
        &mut self,
        link: &mut dyn Link,
        hits: &[Hit],
        lost: &[Source],
        wait: Tick,
    ) -> Option<Vec<ReadEnd>> {
        let Some(binding) = self.held.clone() else {
            return Some(vec![ReadEnd::Unbound; hits.len()]);
        };
        let deadline = link.now() + wait;
        let mut ends: Vec<Option<ReadEnd>> = vec![None; hits.len()];
        let mut out = Vec::new();
        for (at, hit) in hits.iter().enumerate() {
            if lost.contains(&hit.source) {
                ends[at] = Some(ReadEnd::Denied);
                continue;
            }
            match self.ask(link, &binding, hit, deadline) {
                Ok(id) => out.push(Asked {
                    at,
                    id,
                    expected: hit.revision,
                }),
                Err(end) => ends[at] = Some(end),
            }
        }
        while !out.is_empty() {
            match link.wait(deadline) {
                Event::Deadline => break,
                Event::Cancel => return None,
                Event::Reply(reply) => self.pair(reply, &binding, &mut out, &mut ends),
            }
        }
        let ended = |end: Option<ReadEnd>| end.unwrap_or(ReadEnd::NoReply);
        Some(ends.into_iter().map(ended).collect())
    }

    fn ask(
        &mut self,
        link: &mut dyn Link,
        binding: &Binding,
        hit: &Hit,
        deadline: Tick,
    ) -> Result<RequestId, ReadEnd> {
        if hit.source == OWN {
            return Err(self.read_own(binding.scope.principal, hit.key, hit.revision));
        }
        let Some(id) = self.mint() else {
            self.record.push(Entry::Rejected(Why::Clock));
            return Err(ReadEnd::Rejected(Why::Clock));
        };
        let read = Read {
            binding: binding.id,
            id,
            source: hit.source,
            key: hit.key,
            expected: hit.revision,
            deadline,
        };
        link.send(Request::Read(read));
        Ok(id)
    }

    fn pair(
        &mut self,
        reply: Reply,
        binding: &Binding,
        out: &mut Vec<Asked>,
        ends: &mut [Option<ReadEnd>],
    ) {
        let ours = |asked: &Asked| Self::is_reply_to(&reply, asked.id, binding.id);
        let Some(index) = out.iter().position(ours) else {
            self.record.push(Entry::Ignored(reply.id()));
            return;
        };
        let asked = out.remove(index);
        let end = match reply {
            Reply::Read(reply) => self.outcome(reply.outcome, asked.expected),
            _ => {
                self.record.push(Entry::Rejected(Why::Kind));
                ReadEnd::Rejected(Why::Kind)
            }
        };
        ends[asked.at] = Some(end);
    }
}

impl Each {
    fn read_own(&self, principal: &'static str, key: Key, expected: Revision) -> ReadEnd {
        let permitted = self.config.own.get(&key);
        let permitted = permitted.is_some_and(|principals| principals.contains(principal));
        match self.config.own_store.get(&key).filter(|_| permitted) {
            None => ReadEnd::Missing,
            Some(text) => ReadEnd::Content {
                content: text.clone(),
                revision: expected,
                provenance: Provenance {
                    origin: OWN.0,
                    written: 0,
                },
            },
        }
    }

    pub(super) fn outcome(&mut self, outcome: ReadOutcome, expected: Revision) -> ReadEnd {
        match outcome {
            ReadOutcome::Content { revision, .. } if revision != expected => {
                self.record.push(Entry::Rejected(Why::Revision));
                ReadEnd::Rejected(Why::Revision)
            }
            ReadOutcome::Content {
                content,
                revision,
                provenance,
            } => ReadEnd::Content {
                content,
                revision,
                provenance,
            },
            ReadOutcome::Changed => ReadEnd::Changed,
            ReadOutcome::Missing => ReadEnd::Missing,
            ReadOutcome::Denied => ReadEnd::Denied,
            ReadOutcome::Unavailable => ReadEnd::Unavailable,
            ReadOutcome::Ended => ReadEnd::Ended,
        }
    }
}

impl Each {
    pub(super) fn reads(
        &mut self,
        link: &mut dyn Link,
        hits: &[Hit],
        wait: Tick,
    ) -> Option<Vec<ReadEnd>> {
        match self.one_at_a_time {
            true => self.read_each(link, hits, wait),
            false => self.read_all(link, hits, wait),
        }
    }

    fn read_each(&mut self, link: &mut dyn Link, hits: &[Hit], wait: Tick) -> Option<Vec<ReadEnd>> {
        let mut ends = Vec::with_capacity(hits.len());
        for hit in hits {
            if Self::lost(hits, &ends).contains(&hit.source) {
                ends.push(ReadEnd::Denied);
                continue;
            }
            ends.push(self.read_one(link, hit, wait)?);
            if ends.last() == Some(&ReadEnd::Ended) {
                break;
            }
        }
        Some(ends)
    }

    pub fn read_one(&mut self, link: &mut dyn Link, hit: &Hit, wait: Tick) -> Option<ReadEnd> {
        let Some(binding) = self.held.clone() else {
            return Some(ReadEnd::Unbound);
        };
        if hit.source == OWN {
            return Some(self.read_own(binding.scope.principal, hit.key, hit.revision));
        }
        let deadline = link.now() + wait;
        let Some(id) = self.mint() else {
            self.record.push(Entry::Rejected(Why::Clock));
            return Some(ReadEnd::Rejected(Why::Clock));
        };
        let read = Read {
            binding: binding.id,
            id,
            source: hit.source,
            key: hit.key,
            expected: hit.revision,
            deadline,
        };
        link.send(Request::Read(read));
        Some(match self.await_reply(link, id, binding.id, deadline) {
            Waited::Reply(Reply::Read(reply)) => {
                self.by.stood = reply.stands;
                self.outcome(reply.outcome, hit.revision)
            }
            Waited::Reply(_) => {
                self.record.push(Entry::Rejected(Why::Kind));
                ReadEnd::Rejected(Why::Kind)
            }
            Waited::Cancelled => return None,
            Waited::NoReply => ReadEnd::NoReply,
        })
    }
}

impl Each {
    fn lost(hits: &[Hit], ends: &[ReadEnd]) -> Vec<Source> {
        let denied = |(hit, end): (&Hit, &ReadEnd)| (*end == ReadEnd::Denied).then_some(hit.source);
        hits.iter().zip(ends).filter_map(denied).collect()
    }
}
