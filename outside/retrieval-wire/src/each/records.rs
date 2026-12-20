use std::collections::BTreeSet;

use super::Each;
use super::companion::Lacks;
use super::lacks::of_sources;
use crate::consumer::{BindEnd, Entry, FindEnd, Lacking, ReadEnd, Why};
use crate::gate::counted::Phase;
use crate::gate::{Class, Gate, KEPT, Kind, State};
use crate::step::{Evidence, Item, Need, Verdict};
use crate::wire::{
    BindingId, Find, Hit, Key, OWN, Operation, Provenance, Read, Refusal, Reply, Request,
    RequestId, Revision, Scope, Source, Tick,
};
use crate::world::{Event, Link};

pub const CALL: Tick = 4;

/// `MET[i]` names the event whose counter is `Records::met[i]`.
pub const MET: [&str; 17] = [
    "a candidate walk",
    "a claim that the gate denies in the walk",
    "candidates that the class of the own source keeps in the host",
    "an own key that the reread drops",
    "the fallback",
    "a result of more items than the limit",
    "a hit of a reference-only source, withheld",
    "a transient or unlisted source, left out of the Bind",
    "the switch off ahead of the Bind",
    "the switch off behind a return or ahead of a Read",
    "a check ahead of a Read that fails",
    "a late reply behind which selected keys are left",
    "a refresh behind changed",
    "a refresh that answers changed again",
    "a denied Read behind content of its source",
    "the switch off in a call that also met a denied Read",
    "a check ahead of the result that fails",
];

#[derive(Debug, Clone, Default)]
pub struct Records {
    pub(super) gate: Option<Gate>,
    pub(super) skips_reread: bool,
    pub(super) keeps_at_moved: bool,
    pub(super) fills_to_limit: bool,
    pub(super) reads_when_late: bool,
    pub(super) keeps_at_off: bool,
    pub(super) skips_last_check: bool,
    pub(super) checks_lease: bool,
    pub(super) checks_lease_last: bool,
    pub(super) checks_lease_at_bind: bool,
    /// `met[i]` counts the times the event `MET[i]` occurred.
    pub met: [u64; 17],
    pub fell_back: Vec<Key>,
    pub refreshed: Vec<(Source, Key)>,
    pub slack: Tick,
    pub error: Option<tod_kernel::KernelError>,
}

impl Records {
    pub fn is_on(&self) -> bool {
        self.gate.is_some()
    }
}

struct Kept {
    key: Key,
    version: u64,
    statement: String,
}

struct Call<'a> {
    gate: &'a Gate,
    principal: &'static str,
    need: &'a Need,
    deadline: Tick,
    kept: Vec<Kept>,
    lacks: Lacks,
    items: Vec<Item>,
    more: bool,
    covered: bool,
    memory: Vec<Source>,
    read: bool,
    failed: bool,
}

enum Used {
    Item(Item),
    Gap(Lacking),
    Denied,
    Ended,
    Off,
    Moved,
    Late,
    Failed,
}

impl Each {
    pub fn by_the_records(mut self, gate: Gate) -> Self {
        self.by.records.gate = Some(gate);
        self
    }

    pub fn skipping_the_reread(mut self) -> Self {
        self.by.records.skips_reread = true;
        self
    }

    pub fn keeping_at_moved(mut self) -> Self {
        self.by.records.keeps_at_moved = true;
        self
    }

    pub fn filling_to_the_limit(mut self) -> Self {
        self.by.records.fills_to_limit = true;
        self
    }

    pub fn reading_when_late(mut self) -> Self {
        self.by.records.reads_when_late = true;
        self
    }

    pub fn keeping_memories_at_off(mut self) -> Self {
        self.by.records.keeps_at_off = true;
        self
    }

    pub fn with_no_last_check(mut self) -> Self {
        self.by.records.skips_last_check = true;
        self
    }

    pub fn checking_the_lease(mut self) -> Self {
        self.by.records.checks_lease = true;
        self
    }

    pub fn checking_the_lease_ahead_of_the_bind(mut self) -> Self {
        self.by.records.checks_lease_at_bind = true;
        self
    }

    pub fn checking_the_lease_last(mut self) -> Self {
        self.by.records.checks_lease_last = true;
        self
    }
}

impl Each {
    pub(super) fn recorded(
        &mut self,
        link: &mut dyn Link,
        principal: &'static str,
        session: Option<&'static str>,
        need: &Need,
    ) -> Verdict {
        let Some(gate) = self.by.records.gate.clone() else {
            return Verdict::Cancelled;
        };
        gate.begin(principal);
        gate.enter(Phase::Walk);
        self.by.records.error = None;
        self.by.records.fell_back.clear();
        self.by.records.refreshed.clear();
        let mut call = Call {
            gate: &gate,
            principal,
            need,
            deadline: 0,
            kept: Vec::new(),
            lacks: Lacks::default(),
            items: Vec::new(),
            more: false,
            covered: false,
            memory: Vec::new(),
            read: false,
            failed: false,
        };
        if self.lease_lost(&gate, principal) {
            self.fails(&gate);
            return Verdict::Cancelled;
        }
        if need.sources.contains(&OWN) {
            self.walked(&mut call);
        }
        if self.fails(&gate) {
            return Verdict::Cancelled;
        }
        gate.enter(Phase::Reread);
        call.deadline = link.now() + CALL * need.wait + self.by.records.slack;
        self.provided(link, session, &mut call);
        self.held = None;
        if self.by.records.checks_lease && self.fails(&gate) {
            return Verdict::Cancelled;
        }
        gate.reached(Kind::Close);
        self.last_check(&mut call);
        self.fallback(&mut call);
        if self.by.records.checks_lease_last && !gate.leased(principal) {
            self.fails(&gate);
            return Verdict::Cancelled;
        }
        if self.fails(&gate) {
            return Verdict::Cancelled;
        }
        let met = &mut self.by.records.met;
        met[5] += u64::from(call.items.len() > need.limit);
        let evidence = Evidence {
            count: call.items.len(),
            items: call.items,
            more: call.more,
        };
        self.conclude(need, evidence, call.lacks.0)
    }

    fn fails(&mut self, gate: &Gate) -> bool {
        self.by.records.error = gate.failed();
        self.by.records.error.is_some()
    }

    fn lease_lost(&self, gate: &Gate, principal: &'static str) -> bool {
        self.by.records.checks_lease && !gate.leased(principal)
    }

    fn last_check(&mut self, call: &mut Call) {
        let records = &mut self.by.records;
        let skips = records.skips_last_check || records.keeps_at_moved;
        if !call.read || call.failed || skips || call.gate.stands(call.principal) {
            return;
        }
        records.met[16] += 1;
        call.items.retain(|item| item.source == OWN);
        for source in std::mem::take(&mut call.memory) {
            call.lacks.put(source, Lacking::Denied);
        }
    }

    fn walked(&mut self, call: &mut Call) {
        let met = &mut self.by.records.met;
        met[0] += 1;
        for key in call.gate.walk() {
            let Some(served) = call.gate.read(call.principal, key) else {
                if call.gate.failed().is_some() {
                    return;
                }
                met[1] += 1;
                continue;
            };
            if served.state != State::Verified {
                continue;
            }
            if call.kept.len() == KEPT {
                call.lacks.put(OWN, Lacking::Part);
                break;
            }
            call.kept.push(Kept {
                key,
                version: served.version,
                statement: served.statement,
            });
        }
    }

    fn off(link: &mut dyn Link, gate: &Gate) -> bool {
        if link.switched_off() {
            gate.held().disabled = true;
        }
        gate.is_off()
    }

    fn heard(
        &mut self,
        link: &mut dyn Link,
        gate: &Gate,
        ids: (RequestId, BindingId),
        deadline: Tick,
    ) -> Option<Reply> {
        loop {
            match link.wait(deadline) {
                Event::Deadline => return None,
                Event::Cancel => gate.held().disabled = true,
                Event::Reply(reply) if Self::is_reply_to(&reply, ids.0, ids.1) => {
                    return Some(reply);
                }
                Event::Reply(reply) => self.record.push(Entry::Ignored(reply.id())),
            }
        }
    }
}

impl Each {
    fn provided(&mut self, link: &mut dyn Link, session: Option<&'static str>, call: &mut Call) {
        let (gate, need) = (call.gate, call.need);
        let subject = need.sources.contains(&OWN);
        if Self::off(link, gate) {
            self.by.records.met[8] += 1;
            let every = need.sources.iter();
            every.for_each(|source| call.lacks.put(*source, Lacking::SwitchedOff));
            return;
        }
        let mut names = Vec::new();
        let home = gate.reads_home(call.principal);
        for source in need.sources.iter().copied().filter(|at| *at != OWN) {
            match gate.class(source).filter(|_| home) {
                _ if !home => call.lacks.put(source, Lacking::Denied),
                None => call.lacks.put(source, Lacking::Rejected),
                Some(Class::Transient) => call.lacks.put(source, Lacking::WithheldTransient),
                Some(_) => names.push(source),
            }
        }
        let left_out = need.sources.len() - usize::from(subject) - names.len();
        self.by.records.met[7] += u64::from(left_out > 0);
        let durable = |source: &Source| gate.class(*source) == Some(Class::Durable);
        let reads = names.iter().any(durable);
        let class = gate.class(OWN);
        match class.filter(|_| subject) {
            _ if !subject => {}
            None => call.lacks.put(OWN, Lacking::Rejected),
            Some(Class::Durable) => {}
            Some(Class::ReferenceOnly) => call.lacks.put(OWN, Lacking::WithheldReference),
            Some(Class::Transient) => call.lacks.put(OWN, Lacking::WithheldTransient),
        }
        let goes = subject && class == Some(Class::Durable) && !call.kept.is_empty();
        self.by.records.met[2] += u64::from(subject && !goes && !call.kept.is_empty());
        if goes {
            names.push(OWN);
        }
        if names.is_empty() {
            return;
        }
        if self.by.records.checks_lease_at_bind && !gate.leased(call.principal) {
            return;
        }
        let asked = self.asks(call.principal, &names, reads);
        let end = self.bind_under(link, gate, asked, session, call.deadline);
        if self.lease_lost(gate, call.principal) {
            return;
        }
        let why = match end {
            _ if Self::off(link, gate) => Some(Lacking::SwitchedOff),
            BindEnd::Bound => None,
            BindEnd::Refused(Refusal::Version) => Some(Lacking::Unavailable),
            BindEnd::Refused(Refusal::Session) | BindEnd::Rejected(_) => Some(Lacking::Rejected),
            BindEnd::Refused(_) => Some(Lacking::Denied),
            BindEnd::NoReply | BindEnd::Cancelled => Some(Lacking::NoReply),
        };
        if let Some(why) = why {
            self.by.records.met[9] += u64::from(why == Lacking::SwitchedOff);
            names.iter().for_each(|source| call.lacks.put(*source, why));
            return;
        }
        let held = self
            .held
            .as_ref()
            .map(|binding| binding.scope.sources.clone());
        let held = held.unwrap_or_default();
        let (granted, refused): (Vec<Source>, Vec<Source>) =
            names.iter().partition(|source| held.contains(*source));
        refused
            .iter()
            .for_each(|source| call.lacks.put(*source, Lacking::Denied));
        if !granted.is_empty() {
            self.found(link, call, &granted);
        }
    }

    fn asks(&self, principal: &'static str, names: &[Source], reads: bool) -> Scope {
        let mut operations: BTreeSet<Operation> = [Operation::Find].into();
        if reads {
            operations.insert(Operation::Read);
        }
        Scope {
            workspace: self.config.workspace,
            principal,
            sources: names.iter().copied().collect(),
            operations,
        }
    }
}

impl Each {
    fn found(&mut self, link: &mut dyn Link, call: &mut Call, granted: &[Source]) {
        let every = |call: &mut Call, why: Lacking| {
            granted
                .iter()
                .for_each(|source| call.lacks.put(*source, why));
        };
        let found = match self.find_under(link, call, granted) {
            _ if call.gate.failed().is_some() => return,
            FindEnd::Found(found) => found,
            FindEnd::Cancelled => {
                self.by.records.met[9] += 1;
                return every(call, Lacking::SwitchedOff);
            }
            end => return every(call, Self::lack_of_find(&end)),
        };
        if Self::repeats(&found.hits) {
            self.record.push(Entry::Rejected(Why::Twice));
            return every(call, Lacking::Rejected);
        }
        let covers = of_sources(granted, &found);
        for lack in &covers {
            call.lacks.put(lack.source, lack.why);
        }
        let bars = |source: Source| {
            let part = |why: Lacking| why == Lacking::Part;
            covers
                .iter()
                .any(|lack| lack.source == source && !part(lack.why))
        };
        call.covered = granted.contains(&OWN) && !bars(OWN);
        call.more = found.cut;
        let mut hits = Vec::new();
        for hit in found.hits.iter().filter(|hit| !bars(hit.source)) {
            let durable = call.gate.class(hit.source) == Some(Class::Durable);
            if hit.source != OWN && !durable {
                self.by.records.met[6] += 1;
                call.lacks.put(hit.source, Lacking::WithheldReference);
                continue;
            }
            hits.push(*hit);
        }
        self.consumed(link, call, &hits, granted);
    }

    fn find_under(&mut self, link: &mut dyn Link, call: &Call, granted: &[Source]) -> FindEnd {
        let Some(binding) = self.held.clone() else {
            return FindEnd::Unbound;
        };
        let asked: BTreeSet<Source> = granted.iter().copied().collect();
        let candidates: BTreeSet<Key> = match asked.contains(&OWN) {
            true => call.kept.iter().map(|kept| kept.key).collect(),
            false => BTreeSet::new(),
        };
        let Some(id) = self.mint() else {
            return self.reject(Why::Clock);
        };
        let find = Request::Find(Find {
            binding: binding.id,
            id,
            query: call.need.query,
            sources: asked.clone(),
            candidates: candidates.clone(),
            limit: call.need.limit,
            deadline: call.deadline,
        });
        link.send(find.clone());
        call.gate.left(&find);
        let reply = self.heard(link, call.gate, (id, binding.id), call.deadline);
        if self.lease_lost(call.gate, call.principal) {
            return FindEnd::NoReply;
        }
        if Self::off(link, call.gate) {
            return FindEnd::Cancelled;
        }
        match reply {
            None => FindEnd::NoReply,
            Some(Reply::Find(reply)) if Self::states_end(&reply) => FindEnd::Ended,
            Some(Reply::Find(reply)) => self.accept(reply, &asked, &candidates, call.need.limit),
            Some(_) => self.reject(Why::Kind),
        }
    }

    fn read_under(
        &mut self,
        link: &mut dyn Link,
        call: &Call,
        hit: &Hit,
        expected: Revision,
    ) -> (ReadEnd, Option<Revision>) {
        let Some(binding) = self.held.clone() else {
            return (ReadEnd::Unbound, None);
        };
        let Some(id) = self.mint() else {
            self.record.push(Entry::Rejected(Why::Clock));
            return (ReadEnd::Rejected(Why::Clock), None);
        };
        let read = Request::Read(Read {
            binding: binding.id,
            id,
            source: hit.source,
            key: hit.key,
            expected,
            deadline: call.deadline,
        });
        link.send(read.clone());
        call.gate.left(&read);
        match self.heard(link, call.gate, (id, binding.id), call.deadline) {
            Some(Reply::Read(reply)) => (self.outcome(reply.outcome, expected), reply.stands),
            Some(_) => {
                self.record.push(Entry::Rejected(Why::Kind));
                (ReadEnd::Rejected(Why::Kind), None)
            }
            None => (ReadEnd::NoReply, None),
        }
    }
}

impl Each {
    fn consumed(&mut self, link: &mut dyn Link, call: &mut Call, hits: &[Hit], granted: &[Source]) {
        let memory: Vec<Source> = granted.iter().copied().filter(|at| *at != OWN).collect();
        call.memory = memory.clone();
        let (mut denied, mut stopped) = (BTreeSet::new(), None);
        let (mut off, mut moved, mut left_late) = (false, false, false);
        for hit in hits {
            let source = hit.source;
            if source == OWN {
                self.reread(call, hit.key);
                continue;
            }
            if denied.contains(&source) {
                continue;
            }
            if let Some(why) = stopped {
                left_late |= why == Lacking::NoReply;
                call.lacks.put(source, why);
                continue;
            }
            let every = |call: &mut Call, why: Lacking| {
                memory.iter().for_each(|at| call.lacks.put(*at, why));
            };
            match self.one(link, call, hit) {
                Used::Item(item) => {
                    call.read = true;
                    call.items.push(item);
                }
                Used::Gap(why) => call.lacks.put(source, why),
                Used::Denied => {
                    let held = call.items.iter().any(|item| item.source == source);
                    self.by.records.met[14] += u64::from(held);
                    denied.insert(source);
                    call.lacks.put(source, Lacking::Denied);
                }
                Used::Ended => {
                    stopped = Some(Lacking::Ended);
                    every(call, Lacking::Ended);
                }
                Used::Off => {
                    self.by.records.met[9] += 1;
                    self.by.records.met[15] += u64::from(!denied.is_empty());
                    (off, stopped) = (true, Some(Lacking::SwitchedOff));
                    every(call, Lacking::SwitchedOff);
                }
                Used::Moved if self.by.records.keeps_at_moved => {
                    self.by.records.met[10] += 1;
                    call.lacks.put(source, Lacking::Denied);
                }
                Used::Moved => {
                    self.by.records.met[10] += 1;
                    (moved, stopped) = (true, Some(Lacking::Denied));
                    call.failed = true;
                    every(call, Lacking::Denied);
                }
                Used::Late => {
                    call.lacks.put(source, Lacking::NoReply);
                    if !self.by.records.reads_when_late {
                        stopped = Some(Lacking::NoReply);
                    }
                }
                Used::Failed => break,
            }
        }
        self.by.records.met[11] += u64::from(left_late);
        call.items.retain(|item| !denied.contains(&item.source));
        if moved || (off && !self.by.records.keeps_at_off) {
            call.items.retain(|item| item.source == OWN);
        }
    }

    fn one(&mut self, link: &mut dyn Link, call: &Call, hit: &Hit) -> Used {
        let mut expected = hit.revision;
        for refresh in [false, true] {
            if self.lease_lost(call.gate, call.principal) {
                return Used::Failed;
            }
            if Self::off(link, call.gate) {
                return Used::Off;
            }
            if !call.gate.stands(call.principal) {
                return Used::Moved;
            }
            let (end, stands) = self.read_under(link, call, hit, expected);
            if self.lease_lost(call.gate, call.principal) {
                return Used::Failed;
            }
            if Self::off(link, call.gate) {
                return Used::Off;
            }
            let met = &mut self.by.records.met;
            match (end, stands) {
                (
                    ReadEnd::Content {
                        content,
                        revision,
                        provenance,
                    },
                    _,
                ) => {
                    call.gate.expose(call.principal);
                    if call.gate.failed().is_some() {
                        return Used::Failed;
                    }
                    if refresh {
                        self.by.records.refreshed.push((hit.source, hit.key));
                    }
                    let (source, key) = (hit.source, hit.key);
                    return Used::Item(Item {
                        source,
                        key,
                        revision,
                        content,
                        provenance,
                    });
                }
                (ReadEnd::Changed, Some(stands)) if !refresh => {
                    met[12] += 1;
                    expected = stands;
                }
                (ReadEnd::Changed, _) => {
                    met[13] += u64::from(refresh);
                    return Used::Gap(Lacking::Stale);
                }
                (ReadEnd::Missing, _) => return Used::Gap(Lacking::Missing),
                (ReadEnd::Denied, _) => return Used::Denied,
                (ReadEnd::Ended, _) => return Used::Ended,
                (ReadEnd::NoReply, _) => return Used::Late,
                (end, _) => return Used::Gap(Self::lack_of_read(&end)),
            }
        }
        Used::Gap(Lacking::Stale)
    }
}

impl Each {
    fn reread(&mut self, call: &mut Call, key: Key) -> bool {
        let Some(kept) = call.kept.iter().find(|kept| kept.key == key) else {
            call.lacks.put(OWN, Lacking::Rejected);
            return false;
        };
        let item = |statement: String| Item {
            source: OWN,
            key,
            revision: Revision(kept.version),
            content: statement,
            provenance: Provenance {
                origin: OWN.0,
                written: 0,
            },
        };
        if self.by.records.skips_reread {
            call.items.push(item(kept.statement.clone()));
            return true;
        }
        let why = match call.gate.read(call.principal, key) {
            None if call.gate.failed().is_some() => return false,
            None => Lacking::Denied,
            Some(served) if served.version != kept.version => Lacking::Stale,
            Some(served) if served.state != State::Verified => Lacking::Stale,
            Some(served) => {
                call.items.push(item(served.statement));
                return true;
            }
        };
        self.by.records.met[3] += 1;
        call.lacks.put(OWN, why);
        false
    }

    fn fallback(&mut self, call: &mut Call) {
        if call.kept.is_empty() || call.covered {
            return;
        }
        self.by.records.met[4] += 1;
        let limit = call.need.limit;
        let room = match self.by.records.fills_to_limit {
            true => limit.saturating_sub(call.items.len()),
            false => limit,
        };
        let keys: Vec<Key> = call.kept.iter().take(room).map(|kept| kept.key).collect();
        for key in keys {
            if self.reread(call, key) {
                self.by.records.fell_back.push(key);
            }
        }
        call.more |= call.kept.len() > limit;
    }
}
