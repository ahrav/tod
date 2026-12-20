use std::collections::{BTreeMap, BTreeSet};

use crate::marks::{HIDE, REMOVAL, WRITE, mark};
use crate::sides::Sides;
use crate::wire::{Binding, BindingId, Key, Request, Revision, Source, Tick, Version};

mod answers;
mod noted;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Doc {
    pub revision: Revision,
    pub text: String,
    pub origin: &'static str,
    pub written: Tick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Outage {
    #[default]
    None,
    Silent,
    Stated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stray {
    #[default]
    None,
    Instead,
    Ahead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Put(Source, Key, &'static str),
    Remove(Source, Key),
    Hide(&'static str, Source, Key),
    Deny(Source),
    Down(Source),
    Up(Source),
    LagReads(Source),
    DenyRead,
    End,
}

#[derive(Debug, Clone, Default)]
pub struct Controls {
    pub unreached: BTreeMap<Source, BTreeSet<Key>>,
    pub frozen: BTreeMap<Source, BTreeMap<Key, Doc>>,
    pub read_lag: BTreeMap<Source, BTreeMap<Key, Doc>>,
    pub stale_reads: bool,
    pub denied: BTreeSet<Source>,
    pub down: BTreeSet<Source>,
    pub outage: Outage,
    pub lower_version: Option<Version>,
    pub stray: Stray,
    pub delay: Tick,
    pub echo: bool,
    pub widens: bool,
    pub offers_all: bool,
    pub silent_change: bool,
    pub hidden_reads_denied: bool,
    pub overfull: bool,
    pub spill: bool,
    pub forgets: BTreeSet<Source>,
    pub after_find: Vec<Edit>,
    pub ends_next: u32,
    pub end_after_finds: u32,
    pub at_read: Vec<(u32, Edit)>,
    pub reads_seen: u32,
    pub rewrites: u32,
    pub rewrites_again: u32,
    pub read_before: BTreeSet<(Source, Key)>,
}

#[derive(Debug, Clone, Default)]
pub struct Provider {
    pub versions: BTreeSet<Version>,
    pub workspaces: BTreeSet<&'static str>,
    pub grants: BTreeMap<&'static str, BTreeSet<Source>>,
    pub needs_session: bool,
    pub docs: BTreeMap<(Source, Key), Doc>,
    pub hidden: BTreeSet<(&'static str, Source, Key)>,
    pub controls: Controls,
    pub sides: Sides,
    pub at_find: BTreeMap<(Source, Key), Doc>,
    pub log: Vec<Request>,
    pub ended: BTreeSet<BindingId>,
    pub term: Option<Tick>,
    sessions: BTreeMap<BindingId, (&'static str, Option<&'static str>)>,
    hidden_late: usize,
    bindings: BTreeMap<BindingId, Binding>,
    writes: u64,
}

impl Provider {
    pub fn put(&mut self, source: Source, key: Key, text: &str) -> Revision {
        if !self.log.is_empty() {
            mark(WRITE);
        }
        self.writes += 1;
        let revision = Revision(self.writes);
        let doc = Doc {
            revision,
            text: text.to_owned(),
            origin: source.0,
            written: self.writes,
        };
        self.docs.insert((source, key), doc);
        revision
    }

    pub fn remove(&mut self, source: Source, key: Key) {
        if !self.log.is_empty() {
            mark(REMOVAL);
        }
        self.docs.remove(&(source, key));
    }

    pub fn hide(&mut self, principal: &'static str, source: Source, key: Key) {
        if !self.log.is_empty() {
            mark(HIDE);
            self.hidden_late += 1;
        }
        self.hidden.insert((principal, source, key));
    }

    pub fn freeze(&mut self, source: Source) {
        let view = self.truth(source);
        self.controls.frozen.insert(source, view);
    }

    pub fn apply(&mut self, edit: Edit) {
        match edit {
            Edit::Put(source, key, text) => {
                self.put(source, key, text);
            }
            Edit::Remove(source, key) => self.remove(source, key),
            Edit::Hide(principal, source, key) => self.hide(principal, source, key),
            Edit::Deny(source) => {
                self.controls.denied.insert(source);
            }
            Edit::Down(source) => {
                self.controls.down.insert(source);
            }
            Edit::Up(source) => {
                self.controls.down.remove(&source);
            }
            Edit::LagReads(source) => {
                let view = self.truth(source);
                self.controls.read_lag.insert(source, view);
            }
            Edit::End => self.end_all(),
            Edit::DenyRead => {}
        }
    }

    pub fn end_all(&mut self) {
        self.ended.extend(self.bindings.keys().copied());
    }

    pub fn end_session(&mut self, workspace: &'static str, session: Option<&'static str>) {
        let of = |(id, made): (&BindingId, &(&'static str, Option<&'static str>))| {
            (*made == (workspace, session)).then_some(*id)
        };
        self.ended.extend(self.sessions.iter().filter_map(of));
    }

    pub(crate) fn expire(&mut self, now: Tick) {
        let due = |(id, binding): (&BindingId, &Binding)| {
            binding.ends.is_some_and(|ends| ends <= now).then_some(*id)
        };
        self.ended.extend(self.bindings.iter().filter_map(due));
    }

    pub fn finds(&self) -> usize {
        let find = |request: &&Request| matches!(request, Request::Find(_));
        self.log.iter().filter(find).count()
    }

    pub fn reads(&self) -> usize {
        let read = |request: &&Request| matches!(request, Request::Read(_));
        self.log.iter().filter(read).count()
    }

    pub fn bindings(&self) -> usize {
        self.bindings.len()
    }

    pub fn truth(&self, source: Source) -> BTreeMap<Key, Doc> {
        let of_source =
            |((at, key), doc): (&(Source, Key), &Doc)| (*at == source).then(|| (*key, doc.clone()));
        self.docs.iter().filter_map(of_source).collect()
    }
}

pub fn matches(query: &str, text: &str) -> bool {
    answers::score(query, text) > 0
}

impl Provider {
    pub fn made_for(&self, id: BindingId) -> Option<&'static str> {
        self.bindings
            .get(&id)
            .map(|binding| binding.scope.principal)
    }
}
