use std::collections::{BTreeMap, BTreeSet};

use crate::flaw::Flaw;
use crate::sides::Picks;
use crate::wire::{
    Binding, BindingId, Cause, Key, Provenance, Refusal, Reply, RequestId, Revision, Source, Tick,
    Version,
};
use crate::world::{Event, Link};

mod bind;
mod find;
mod read;

pub use find::{FindEnd, Found};
pub use read::ReadEnd;

#[derive(Debug, Clone, Default)]
pub struct Config {
    pub workspace: &'static str,
    pub version: Version,
    pub bind_wait: Tick,
    /// `own` maps each record key to the principals allowed to see that record.
    pub own: BTreeMap<Key, BTreeSet<&'static str>>,
    pub own_store: BTreeMap<Key, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Version,
    Kind,
    OverLimit,
    UnaskedSource,
    Unoffered,
    Revision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lacking {
    Part,
    Stale,
    Denied,
    Unavailable,
    Unreported,
    NoReply,
    Rejected,
    Changed,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lack {
    pub source: Source,
    pub key: Option<Key>,
    pub why: Lacking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    Ignored(Option<RequestId>),
    Rejected(Why),
    Gap(Lack),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindEnd {
    Bound,
    Refused(Refusal),
    Rejected(Why),
    NoReply,
    Cancelled,
}

pub(crate) enum Waited {
    Reply(Reply),
    Cancelled,
    NoReply,
}

type Kept = (BindingId, Revision, String, Provenance);

#[derive(Debug, Clone, Default)]
pub struct Store {
    pub starts: u64,
    pub bindings: BTreeMap<(&'static str, &'static str), (Binding, &'static str)>,
    pub seen: BTreeMap<(Source, Key), Revision>,
}

#[derive(Debug, Clone, Default)]
pub struct Consumer {
    config: Config,
    pub(crate) flaw: Flaw,
    pub(crate) picks: Picks,
    store: Store,
    held: Option<Binding>,
    bound_as: Option<(&'static str, Vec<Source>, Option<&'static str>)>,
    acts_for: &'static str,
    ids: u64,
    seen: BTreeMap<(Source, Key), Revision>,
    kept: BTreeMap<(Source, Key), Kept>,
    pub record: Vec<Entry>,
}

impl Consumer {
    pub fn new(config: Config) -> Self {
        Consumer {
            config,
            ..Consumer::default()
        }
    }

    pub fn started(config: Config, picks: Picks, mut store: Store) -> Self {
        store.starts += 1;
        Consumer {
            config,
            picks,
            store,
            ..Consumer::default()
        }
    }

    #[cfg(feature = "mutants")]
    pub fn flawed(config: Config, flaw: Flaw) -> Self {
        Consumer {
            config,
            flaw,
            ..Consumer::default()
        }
    }

    #[cfg(feature = "mutants")]
    pub fn with_flaw(mut self, flaw: Flaw) -> Self {
        self.flaw = flaw;
        if flaw == Flaw::ResumesRevisions {
            self.seen = self.store.seen.clone();
        }
        self
    }

    pub fn store(&self) -> Store {
        let resumes = self.flaw == Flaw::ResumesRevisions;
        Store {
            seen: self
                .seen
                .iter()
                .filter(|_| resumes)
                .map(|(slot, revision)| (*slot, *revision))
                .collect(),
            ..self.store.clone()
        }
    }

    pub(crate) fn forget(&mut self, source: Source, key: Key) {
        let slot = self.slot(source, key);
        self.seen.remove(&slot);
    }

    pub fn kept_keys(&self) -> Vec<(Source, Key)> {
        self.seen.keys().copied().collect()
    }

    pub fn binding(&self) -> Option<&Binding> {
        self.held.as_ref()
    }

    pub fn expected(&self, source: Source, key: Key) -> Option<Revision> {
        self.seen.get(&self.slot(source, key)).copied()
    }

    fn slot(&self, source: Source, key: Key) -> (Source, Key) {
        match self.flaw {
            Flaw::KeyAlone => (Source(""), key),
            _ => (source, key),
        }
    }

    fn next_id(&mut self, binding: BindingId) -> RequestId {
        if self.flaw != Flaw::ReusesIds || self.ids == 0 {
            self.ids += 1;
        }
        let both = (self.store.starts << 44) | ((binding.0 & 0x3fff_ffff) << 14) | self.ids;
        match (self.flaw, self.picks.ids_from_store) {
            (Flaw::CounterAlone, _) => RequestId(self.ids),
            _ if self.picks.ids_from_both => RequestId(both),
            (_, true) => RequestId((self.store.starts << 32) | self.ids),
            (_, false) => RequestId((binding.0 << 32) | self.ids),
        }
    }

    fn rows_alone(&self) -> Option<Cause> {
        match self.flaw {
            Flaw::RowsAsksAgain => Some(Cause::Unavailable),
            Flaw::RowsAsksOnce => Some(Cause::Denied),
            _ => None,
        }
    }

    fn narrowed(&self, reply: Reply) -> Reply {
        match (self.rows_alone(), reply) {
            (Some(cause), Reply::Find(mut found)) => {
                for gap in &mut found.gaps {
                    gap.cause = cause;
                }
                found.cut = false;
                Reply::Find(found)
            }
            (_, reply) => reply,
        }
    }

    pub(crate) fn await_reply(
        &mut self,
        link: &mut dyn Link,
        id: RequestId,
        deadline: Tick,
    ) -> Waited {
        let until = match self.flaw {
            Flaw::WaitsPastDeadline => deadline + 1_000,
            _ => deadline,
        };
        loop {
            match link.wait(until) {
                Event::Deadline => return Waited::NoReply,
                Event::Cancel if self.flaw == Flaw::DeafToCancel => {}
                Event::Cancel => return Waited::Cancelled,
                Event::Reply(reply) => {
                    let ours = reply.id() == Some(id);
                    let any = self.flaw == Flaw::AnyRequestId && reply.id().is_some();
                    if ours || any {
                        return Waited::Reply(self.narrowed(reply));
                    }
                    self.record.push(Entry::Ignored(reply.id()));
                }
            }
        }
    }
}
