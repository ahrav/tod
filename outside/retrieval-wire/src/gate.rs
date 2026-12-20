//! `Gate` clones share the host's claims, reader sets, and source retention classes.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use tod_kernel::KernelError;

use crate::consumer::Config;
use crate::wire::{Key, Request, Source};

pub mod counted;
pub mod kernel;
mod served;
pub mod shelf;

use counted::{Cost, Phase};
use kernel::Backed;
use shelf::Store;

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
    Renew,
    Take,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bind,
    Find,
    /// `Read(n)` is the n-th Read of the call, counted from 1.
    Read(u32),
    Walk,
    Close,
    /// `Put` precedes the fenced put of `exposed`.
    Put,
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
    pub read_private: bool,
    pub reads: u64,
    pub acting: Option<&'static str>,
    pub homes: BTreeMap<Key, &'static str>,
    pub flagged: BTreeSet<Key>,
    pub loose_version: bool,
    pub deep: bool,
    pub fresh_at_fence: bool,
    pub pause_micros: u64,
    pub renewed: u32,
    pub taken: bool,
    pub cancelled: bool,
    pub lost_at: Option<Kind>,
    sent: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Met {
    /// A lease check with its answer: `true` where the lease held.
    Check(bool),
    /// A request left for the provider.
    Left,
    /// A gate read of one claim.
    Read,
}

/// For `Met::Check`, `began` and `ended` bracket the lease check. For `Met::Left`, `left` reads `began` and `stamp` reads `ended`.
#[derive(Debug, Clone, Copy)]
pub struct Stamp {
    pub met: Met,
    pub began: Instant,
    pub ended: Instant,
}

#[derive(Clone, Default)]
pub struct Gate {
    held: Arc<Mutex<Held>>,
    backed: Option<Arc<Backed>>,
    stamps: Option<Arc<Mutex<Vec<Stamp>>>>,
    trail: Arc<Mutex<Option<Trail>>>,
}

/// With a `Trail`, the gate writes one line `mark<TAB>place` to standard error at each place the call reaches. At the place `halt` names, the calling thread sleeps behind its line until the process ends.
#[derive(Debug, Clone, Default)]
pub struct Trail {
    pub halt: Option<String>,
    /// While `late` is true, `expose` records `principal` and returns before marking `put`. `pay` clears `late` and calls `expose` for the last recorded principal, if any.
    pub late: bool,
    owed: Option<&'static str>,
}

impl std::fmt::Debug for Gate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let over = self.backed.is_some();
        f.debug_struct("Gate").field("over_kernel", &over).finish()
    }
}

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
        Gate {
            held: Arc::new(Mutex::new(held)),
            backed: None,
            stamps: None,
            trail: Arc::default(),
        }
    }

    /// Clones of the gate share the trail.
    pub fn trail(&self, halt: Option<String>) {
        self.trail_in_order(halt, false);
    }

    pub fn trail_in_order(&self, halt: Option<String>, late: bool) {
        let mut trail = self.trail.lock().unwrap_or_else(PoisonError::into_inner);
        let owed = None;
        *trail = Some(Trail { halt, late, owed });
    }

    fn owes(&self, principal: &'static str) -> bool {
        let mut trail = self.trail.lock().unwrap_or_else(PoisonError::into_inner);
        match trail.as_mut().filter(|trail| trail.late) {
            Some(trail) => {
                trail.owed = Some(principal);
                true
            }
            None => false,
        }
    }

    pub fn pay(&self) {
        let owed = {
            let mut trail = self.trail.lock().unwrap_or_else(PoisonError::into_inner);
            let trail = trail.as_mut();
            trail.and_then(|trail| {
                trail.late = false;
                trail.owed.take()
            })
        };
        if let Some(principal) = owed {
            self.expose(principal);
        }
    }

    /// `bind`, `find`, and `read n` mark request departures; `n` counts read departures from 1 after `begin`. `check` follows each lease check. `expose` marks `put` before firing `Kind::Put` and `kept` after the put if `self.failed()` returns `None`.
    pub fn mark(&self, place: &str) {
        let halt = {
            let trail = self.trail.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(trail) = trail.as_ref() else {
                return;
            };
            trail.halt.as_deref() == Some(place)
        };
        let line = format!("mark\t{place}\n");
        let _ = std::io::stderr().write_all(line.as_bytes());
        if halt {
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
    }

    /// Clones made after `stamped` share one list of stamps.
    pub fn stamped(mut self) -> Self {
        self.stamps = Some(Arc::default());
        self
    }

    /// `stamps` takes the list and leaves it empty.
    pub fn stamps(&self) -> Vec<Stamp> {
        let taken = |stamps: &Arc<Mutex<Vec<Stamp>>>| {
            std::mem::take(&mut *stamps.lock().unwrap_or_else(PoisonError::into_inner))
        };
        self.stamps.as_ref().map(taken).unwrap_or_default()
    }

    fn stamp(&self, met: Met, began: Instant) {
        if let Some(stamps) = &self.stamps {
            let ended = Instant::now();
            let stamp = Stamp { met, began, ended };
            stamps
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(stamp);
        }
    }

    pub fn over_kernel(config: &Config, sources: &[Source], principals: &[&'static str]) -> Self {
        Self::over_kernel_on(config, sources, principals, &Store::Memory)
    }

    pub fn over_kernel_on(
        config: &Config,
        sources: &[Source],
        principals: &[&'static str],
        on: &Store,
    ) -> Self {
        let mut gate = Gate::of(config, sources);
        let backed = Backed::of(&gate.held(), principals, on);
        gate.backed = Some(Arc::new(backed));
        gate
    }

    pub fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn backed(&self) -> Option<&Backed> {
        self.backed.as_deref()
    }

    /// `restore` keeps the read count.
    pub fn restore(&self, base: &Held) {
        let mut held = self.held();
        let reads = held.reads;
        *held = Held {
            reads,
            ..base.clone()
        };
        let Some(backed) = &self.backed else {
            return;
        };
        match backed.on() {
            Store::Kept(_) => backed.world().follow(&held),
            _ => backed.rebuild(&held),
        }
    }

    pub fn follow(&self) {
        if let Some(backed) = &self.backed {
            let held = self.held().clone();
            backed.world().follow(&held);
        }
    }
}

impl Gate {
    pub fn walk(&self) -> Vec<Key> {
        let held = self.held().clone();
        let keys = match &self.backed {
            Some(backed) => backed.walk(&held),
            None => held.claims.keys().copied().collect(),
        };
        self.fire(Kind::Walk);
        keys
    }

    pub fn leased(&self, principal: &'static str) -> bool {
        let began = Instant::now();
        let held = match &self.backed {
            Some(backed) => backed.leased(principal),
            None => true,
        };
        self.stamp(Met::Check(held), began);
        self.mark("check");
        held
    }

    pub fn read(&self, principal: &'static str, key: Key) -> Option<Served> {
        self.held().reads += 1;
        if let Some(backed) = &self.backed {
            let loose = self.held().loose_version;
            let began = Instant::now();
            let served = backed.read(principal, key, loose);
            self.stamp(Met::Read, began);
            return served;
        }
        let held = self.held();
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
        match &self.backed {
            Some(backed) => backed.standing(principal).0,
            None => self.held().moved.unwrap_or(principal),
        }
    }

    pub fn reads_home(&self, principal: &'static str) -> bool {
        match &self.backed {
            Some(backed) => backed.standing(principal).1,
            None => !self.held().narrowed,
        }
    }

    pub fn stands(&self, principal: &'static str) -> bool {
        match &self.backed {
            Some(backed) => backed.standing(principal) == (principal, true),
            None => self.identity(principal) == principal && self.reads_home(principal),
        }
    }

    pub fn is_off(&self) -> bool {
        self.held().disabled
    }

    pub fn expose(&self, principal: &'static str) {
        if self.owes(principal) {
            return;
        }
        self.mark("put");
        self.fire(Kind::Put);
        let fresh = {
            let mut held = self.held();
            held.exposed = true;
            held.fresh_at_fence
        };
        if let Some(backed) = &self.backed {
            backed.expose(principal, fresh);
        }
        if self.failed().is_none() {
            self.mark("kept");
        }
    }

    pub fn failed(&self) -> Option<KernelError> {
        self.backed.as_ref().and_then(|backed| backed.failed())
    }

    pub fn enter(&self, phase: Phase) {
        if let Some(backed) = &self.backed {
            backed.enter(phase);
        }
    }

    pub fn cost(&self) -> Cost {
        let cost = self.backed.as_ref().map(|backed| backed.cost());
        cost.unwrap_or_default()
    }

    pub fn unlike(&self) -> u64 {
        let held = self.held().clone();
        let unlike = |backed: &Arc<Backed>| backed.unlike(&held);
        self.backed.as_ref().map_or(0, unlike)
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

    pub fn begin(&self, principal: &'static str) {
        {
            let mut held = self.held();
            held.sent = 0;
            held.acting = Some(principal);
        }
        if let Some(backed) = &self.backed {
            backed.clear();
        }
        self.follow();
    }

    /// Each scheduled change fires once, on the next matching request departure. `Kind::Read(n)` matches the nth read departure after `begin`, counting from 1.
    pub fn left(&self, request: &Request) {
        self.stamp(Met::Left, Instant::now());
        match request {
            Request::Bind(_) => self.mark("bind"),
            Request::Find(_) => self.mark("find"),
            Request::Read(_) => {
                let next = self.held().sent + 1;
                self.mark(&format!("read {next}"));
            }
        }
        let pause = self.held().pause_micros;
        if pause > 0 {
            std::thread::sleep(Duration::from_micros(pause));
        }
        let at = match request {
            Request::Bind(_) => Kind::Bind,
            Request::Find(_) => Kind::Find,
            Request::Read(_) => {
                let mut held = self.held();
                held.sent += 1;
                Kind::Read(held.sent)
            }
        };
        self.fire(at);
    }

    pub fn reached(&self, at: Kind) {
        self.fire(at);
    }

    fn fire(&self, at: Kind) {
        let mut held = self.held();
        let due = |laid: &(Kind, Change)| (laid.0 == at).then_some(laid.1);
        let changes: Vec<Change> = held.laid.iter().filter_map(due).collect();
        held.laid.retain(|laid| laid.0 != at);
        for change in &changes {
            held.apply(*change);
        }
        let acting = held.acting;
        drop(held);
        if changes.is_empty() {
            return;
        }
        self.follow();
        for change in changes {
            let applied = match (&self.backed, acting) {
                (Some(backed), Some(principal)) => backed.act(principal, change),
                _ => true,
            };
            if applied {
                self.held().note(change, at);
            }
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
            Change::Renew | Change::Take | Change::Cancel => {}
        }
    }

    fn note(&mut self, change: Change, at: Kind) {
        match change {
            Change::Renew => self.renewed += 1,
            Change::Take => (self.taken, self.lost_at) = (true, self.lost_at.or(Some(at))),
            Change::Cancel => (self.cancelled, self.lost_at) = (true, self.lost_at.or(Some(at))),
            _ => {}
        }
    }
}
