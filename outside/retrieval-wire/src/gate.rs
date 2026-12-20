//! `Gate` clones share the host's claims, reader sets, and source retention classes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::consumer::Config;
use crate::wire::{Key, Request, Source};

pub const KEPT: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Verified,
    Disputed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Durable,
    ReferenceOnly,
    Transient,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub statement: String,
    pub version: u64,
    pub state: State,
    pub readers: BTreeSet<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    pub statement: String,
    pub version: u64,
    pub state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Revoke(Key, &'static str),
    Rewrite(Key),
    Dispute(Key),
    Add(Key, &'static str),
    Move(&'static str),
    Narrow,
    Disable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bind,
    Find,
    /// `Read(n)` is the n-th Read of the call, counted from 1.
    Read(u32),
}

#[derive(Debug, Clone, Default)]
pub struct Held {
    pub claims: BTreeMap<Key, Claim>,
    pub list: BTreeMap<Source, Class>,
    pub laid: Vec<(Kind, Change)>,
    pub moved: Option<&'static str>,
    pub narrowed: bool,
    pub disabled: bool,
    pub exposed: bool,
    pub reads: u64,
    sent: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Gate(Arc<Mutex<Held>>);

impl Gate {
    pub fn of(config: &Config, sources: &[Source]) -> Self {
        let claim = |(key, readers): (&Key, &BTreeSet<&'static str>)| {
            let statement = config.own_store.get(key).cloned().unwrap_or_default();
            let claim = Claim {
                statement,
                version: 1,
                state: State::Verified,
                readers: readers.clone(),
            };
            (*key, claim)
        };
        let held = Held {
            claims: config.own.iter().map(claim).collect(),
            list: sources.iter().map(|at| (*at, Class::Durable)).collect(),
            ..Held::default()
        };
        Gate(Arc::new(Mutex::new(held)))
    }

    pub fn held(&self) -> MutexGuard<'_, Held> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `restore` keeps the read count.
    pub fn restore(&self, base: &Held) {
        let mut held = self.held();
        let reads = held.reads;
        *held = Held {
            reads,
            ..base.clone()
        };
    }
}

impl Gate {
    pub fn walk(&self) -> Vec<Key> {
        self.held().claims.keys().copied().collect()
    }

    pub fn read(&self, principal: &'static str, key: Key) -> Option<Served> {
        let mut held = self.held();
        held.reads += 1;
        let claim = held.claims.get(&key)?;
        claim.readers.contains(principal).then(|| Served {
            statement: claim.statement.clone(),
            version: claim.version,
            state: claim.state,
        })
    }

    pub fn class(&self, source: Source) -> Option<Class> {
        self.held().list.get(&source).copied()
    }

    pub fn identity(&self, principal: &'static str) -> &'static str {
        self.held().moved.unwrap_or(principal)
    }

    pub fn reads_home(&self) -> bool {
        !self.held().narrowed
    }

    pub fn is_off(&self) -> bool {
        self.held().disabled
    }

    pub fn expose(&self) {
        self.held().exposed = true;
    }

    pub fn lay(&self, at: Kind, change: Change) {
        self.held().laid.push((at, change));
    }

    pub fn list(&self, source: Source, class: Option<Class>) {
        let mut held = self.held();
        match class {
            Some(class) => held.list.insert(source, class),
            None => held.list.remove(&source),
        };
    }

    pub fn begin(&self) {
        self.held().sent = 0;
    }

    /// Each scheduled change fires once, on the next matching request departure. `Kind::Read(n)` matches the nth read departure after `begin`, counting from 1.
    pub fn left(&self, request: &Request) {
        let mut held = self.held();
        let at = match request {
            Request::Bind(_) => Kind::Bind,
            Request::Find(_) => Kind::Find,
            Request::Read(_) => {
                held.sent += 1;
                Kind::Read(held.sent)
            }
        };
        let due = |laid: &(Kind, Change)| (laid.0 == at).then_some(laid.1);
        let changes: Vec<Change> = held.laid.iter().filter_map(due).collect();
        held.laid.retain(|laid| laid.0 != at);
        for change in changes {
            held.apply(change);
        }
    }
}

impl Held {
    pub fn apply(&mut self, change: Change) {
        match change {
            Change::Revoke(key, principal) => {
                if let Some(claim) = self.claims.get_mut(&key) {
                    claim.readers.remove(principal);
                }
            }
            Change::Rewrite(key) => {
                if let Some(claim) = self.claims.get_mut(&key) {
                    claim.statement.push_str(", amended");
                    claim.version += 1;
                }
            }
            Change::Dispute(key) => {
                if let Some(claim) = self.claims.get_mut(&key) {
                    claim.state = State::Disputed;
                    claim.version += 1;
                }
            }
            Change::Add(key, principal) => {
                let claim = Claim {
                    statement: format!("orion claim {}", key.0),
                    version: 1,
                    state: State::Verified,
                    readers: [principal].into(),
                };
                self.claims.insert(key, claim);
            }
            Change::Move(principal) => self.moved = Some(principal),
            Change::Narrow => self.narrowed = true,
            Change::Disable => self.disabled = true,
        }
    }
}
