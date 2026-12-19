use super::{Consumer, Entry, Waited, Why};
use crate::flaw::Flaw;
use std::collections::BTreeSet;

use crate::wire::{
    Key, OWN, Provenance, Read, ReadOutcome, Reply, Request, Revision, Source, Tick,
};
use crate::world::Link;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadEnd {
    Content {
        content: String,
        revision: Revision,
        provenance: Provenance,
    },
    Changed,
    Missing,
    Denied,
    Unavailable,
    NoReply,
    Cancelled,
    Rejected(Why),
    Unbound,
    Unseen,
    Ended,
}

impl Consumer {
    pub fn read(&mut self, link: &mut dyn Link, source: Source, key: Key, wait: Tick) -> ReadEnd {
        let Some(binding) = self.held.clone() else {
            return ReadEnd::Unbound;
        };
        let slot = self.slot(source, key);
        let Some(expected) = self.seen.get(&slot).copied() else {
            return ReadEnd::Unseen;
        };
        if self.picks.ends_by_clock && self.past_end(link) {
            return ReadEnd::Ended;
        }
        if source == OWN && self.picks.own_reads_local {
            let permitted =
                |principals: &BTreeSet<&'static str>| principals.contains(self.acts_for);
            let permitted = self.config.own.get(&key).is_some_and(permitted);
            let text = self.config.own_store.get(&key).filter(|_| permitted);
            return match text {
                None => ReadEnd::Missing,
                Some(text) => ReadEnd::Content {
                    content: text.clone(),
                    revision: expected,
                    provenance: Provenance {
                        origin: OWN.0,
                        written: 0,
                    },
                },
            };
        }
        let caches = matches!(self.flaw, Flaw::CachesReads | Flaw::KeepsAcrossBind);
        if let Some((_, revision, content, provenance)) = self.kept.get(&slot)
            && caches
        {
            return ReadEnd::Content {
                content: content.clone(),
                revision: *revision,
                provenance: provenance.clone(),
            };
        }
        let Some(id) = self.next_id(binding.id, link.now()) else {
            self.record.push(Entry::Rejected(Why::Clock));
            return ReadEnd::Rejected(Why::Clock);
        };
        let deadline = link.now() + wait;
        let read = Read {
            binding: binding.id,
            id,
            source,
            key,
            expected,
            deadline,
        };
        link.send(Request::Read(read));
        let outcome = match self.await_reply(link, id, binding.id, deadline) {
            Waited::Reply(Reply::Read(reply)) => reply.outcome,
            Waited::Reply(_) => {
                self.record.push(Entry::Rejected(Why::Kind));
                return ReadEnd::Rejected(Why::Kind);
            }
            Waited::Cancelled => return ReadEnd::Cancelled,
            Waited::NoReply => return ReadEnd::NoReply,
        };
        match (outcome, self.flaw) {
            (ReadOutcome::Content { revision, .. }, flaw)
                if revision != expected && flaw != Flaw::AnyRevision =>
            {
                self.record.push(Entry::Rejected(Why::Revision));
                ReadEnd::Rejected(Why::Revision)
            }
            (
                ReadOutcome::Content {
                    content,
                    revision,
                    provenance,
                },
                _,
            ) => {
                if caches {
                    let kept = (binding.id, revision, content.clone(), provenance.clone());
                    self.kept.insert(slot, kept);
                }
                ReadEnd::Content {
                    content,
                    revision,
                    provenance,
                }
            }
            (ReadOutcome::Changed, Flaw::KeepsOldRevision) => ReadEnd::Changed,
            (ReadOutcome::Changed, _) => {
                self.seen.remove(&slot);
                ReadEnd::Changed
            }
            (ReadOutcome::Missing, Flaw::MissingAsEmpty) => ReadEnd::Content {
                content: String::new(),
                revision: expected,
                provenance: Provenance {
                    origin: source.0,
                    written: 0,
                },
            },
            (ReadOutcome::Missing, _) => {
                self.seen.remove(&slot);
                ReadEnd::Missing
            }
            (ReadOutcome::Denied, Flaw::DeniedAsMissing) => ReadEnd::Missing,
            (ReadOutcome::Denied, _) if self.picks.denied_key_is_gone => {
                self.seen.remove(&slot);
                ReadEnd::Missing
            }
            (ReadOutcome::Denied, _) => ReadEnd::Denied,
            (ReadOutcome::Unavailable, Flaw::UnavailableAsMissing) => ReadEnd::Missing,
            (ReadOutcome::Unavailable, _) => ReadEnd::Unavailable,
            (ReadOutcome::Ended, _) => ReadEnd::Ended,
        }
    }
}
