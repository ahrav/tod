use super::{Ruled, Waited};
use crate::consumer::{Entry, ReadEnd, Why};
use crate::wire::{
    Key, OWN, Provenance, Read, ReadOutcome, Reply, Request, Revision, Source, Tick,
};
use crate::world::Link;

impl Ruled {
    pub fn read(&mut self, link: &mut dyn Link, source: Source, key: Key, wait: Tick) -> ReadEnd {
        let Some(binding) = self.held.clone() else {
            return ReadEnd::Unbound;
        };
        let Some(expected) = self.seen.get(&(source, key)).copied() else {
            return ReadEnd::Unseen;
        };
        if source == OWN {
            return self.read_own(binding.scope.principal, key, expected);
        }
        let deadline = link.now() + wait;
        let Some(id) = self.mint() else {
            self.record.push(Entry::Rejected(Why::Clock));
            return ReadEnd::Rejected(Why::Clock);
        };
        let read = Read {
            binding: binding.id,
            id,
            source,
            key,
            expected,
            deadline,
        };
        link.send(Request::Read(read));
        match self.await_reply(link, id, binding.id, deadline) {
            Waited::Reply(Reply::Read(reply)) => {
                self.outcome(reply.outcome, (source, key), expected)
            }
            Waited::Reply(_) => {
                self.record.push(Entry::Rejected(Why::Kind));
                ReadEnd::Rejected(Why::Kind)
            }
            Waited::Cancelled => ReadEnd::Cancelled,
            Waited::NoReply => ReadEnd::NoReply,
        }
    }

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

    fn outcome(
        &mut self,
        outcome: ReadOutcome,
        slot: (Source, Key),
        expected: Revision,
    ) -> ReadEnd {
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
            ReadOutcome::Changed => {
                self.seen.remove(&slot);
                ReadEnd::Changed
            }
            ReadOutcome::Missing => {
                self.seen.remove(&slot);
                ReadEnd::Missing
            }
            ReadOutcome::Denied => ReadEnd::Denied,
            ReadOutcome::Unavailable => ReadEnd::Unavailable,
            ReadOutcome::Ended => ReadEnd::Ended,
        }
    }
}
