use std::collections::{BTreeMap, BTreeSet};

use crate::flaw::Flaw;
use crate::host::{BASE, Ports};
use crate::sides::Picks;
use crate::wire::{
    Binding, BindingId, Cause, Key, Provenance, Refusal, Reply, RequestId, Revision, Source, Tick,
    Version,
};
use crate::world::{Event, Link};
use tod_core::records::CorrelationId;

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
    Clock,
    Twice,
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
    Missing,
    SwitchedOff,
    WithheldReference,
    WithheldTransient,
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
    drawn: u64,
    ports: Option<Ports>,
    sent: BTreeSet<RequestId>,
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
        let life = if picks.draw_repeats { 0 } else { store.starts };
        Consumer {
            config,
            picks,
            drawn: life.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66_D1CE_4E5B,
            ports: picks.ids_ported.then(|| crate::host::current().start()),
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

    fn minted(&mut self, binding: BindingId, now: Tick) -> RequestId {
        let at = if self.picks.clock_stands_still {
            0
        } else {
            now
        };
        let step = self.drawn.wrapping_mul(6_364_136_223_846_793_005);
        self.drawn = step.wrapping_add(1_442_695_040_888_963_407);
        let draw = u128::from(self.drawn >> 32);
        let (at, bound) = (u128::from(at), u128::from(binding.0));
        match self.picks.ids_from_both {
            true => RequestId(((at & 0xffff) << 48) | ((bound & 0xffff) << 32) | draw),
            false => RequestId(((at & 0xffff_ffff) << 32) | draw),
        }
    }

    fn ported(&mut self) -> Option<RequestId> {
        let ports = self.ports.clone()?;
        for _ in 0..3 {
            let id = CorrelationId::mint(ports.clock.now(), ports.entropy.next_u128())?;
            let id = RequestId(u128::from_be_bytes(id.to_bytes()));
            if !self.picks.new_id_in_binding || self.sent.insert(id) {
                return Some(id);
            }
        }
        None
    }

    fn reads_tick(&self, link: &dyn Link) -> Tick {
        match &self.ports {
            Some(ports) => ports.clock.now().as_millis().saturating_sub(BASE),
            None => link.now(),
        }
    }

    pub(crate) fn past_end(&self, link: &dyn Link) -> bool {
        let ends = self.held.as_ref().and_then(|binding| binding.ends);
        ends.is_some_and(|ends| self.reads_tick(link) >= ends)
    }

    pub(crate) fn unbind(&mut self) {
        self.held = None;
        self.seen.clear();
        self.kept.clear();
        self.sent.clear();
    }

    fn next_id(&mut self, binding: BindingId, now: Tick) -> Option<RequestId> {
        if self.flaw != Flaw::ReusesIds || self.ids == 0 {
            self.ids += 1;
        }
        if self.picks.ids_ported && self.flaw != Flaw::CounterAlone {
            return self.ported();
        }
        if self.picks.ids_minted && self.flaw != Flaw::CounterAlone {
            return Some(self.minted(binding, now));
        }
        let (starts, ids) = (u128::from(self.store.starts), u128::from(self.ids));
        let bound = u128::from(binding.0);
        let both = (starts << 44) | ((bound & 0x3fff_ffff) << 14) | ids;
        Some(match (self.flaw, self.picks.ids_from_store) {
            (Flaw::CounterAlone, _) => RequestId(ids),
            _ if self.picks.ids_from_both => RequestId(both),
            (_, true) => RequestId((starts << 32) | ids),
            (_, false) => RequestId((bound << 32) | ids),
        })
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
        binding: BindingId,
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
                    let named = reply.binding();
                    let unnamed = named.is_none() && self.picks.takes_unnamed;
                    let bound = !self.picks.pairs_by_binding || named == Some(binding) || unnamed;
                    let ours = reply.id() == Some(id) && bound;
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
