//! This module consumes the retrieval port.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

use tod_core::identity::Identity;
use tod_core::ports::record_store::{Expect, IndexEntry, PageLimit, Record, Transaction};
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Binding, Call, Candidate, Content, Cover, FindAnswer, FindRequest,
    Found, Freshness, Hit, MemoryKey, Operation, Provenance, Query, ReadAnswer, ReadRequest,
    Refusal, Retrieval, Revision, SessionName, SourceName, VERSION,
};
use tod_core::records::{
    Claim, ClaimState, CompartmentId, CorrelationId, Cost, Key, RunId, Statement, SubjectId, Task,
    TaskId, Timestamp, TraceKind,
};
use tod_core::trace::{TraceContext, TraceLabel, TracePayload, run_entry_id};
use tod_core::verbs::{LEASE_TERM_MS, Lease, ModelOutcome, ModelPolicy};

use crate::entries::{Asked, asked};
use crate::gate::chain_reads;
use crate::{DenialKind, Kernel, KernelError, Plan};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Retention {
    Durable,
    ReferenceOnly,
    Transient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Reason {
    Absent,
    SwitchedOff,
    Unavailable,
    Dropped,
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GapKind {
    Part,
    Stale,
    Missing,
    Denied,
    Unavailable(Reason),
    Rejected,
    Withheld(Retention),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Gap {
    pub source: SourceName,
    pub kind: GapKind,
}

/// The `Debug` text names a `Record` by `key` and `version` and a `Memory` by `source`, `key` and `revision`.
#[derive(Clone, PartialEq, Eq)]
pub enum Item {
    Record {
        key: Key,
        version: u64,
        statement: Statement,
        deadline: Timestamp,
    },
    Memory {
        source: SourceName,
        key: MemoryKey,
        revision: Revision,
        provenance: Provenance,
        content: Content,
        deadline: Timestamp,
    },
}

impl Item {
    #[must_use]
    pub const fn deadline(&self) -> Timestamp {
        match self {
            Self::Record { deadline, .. } | Self::Memory { deadline, .. } => *deadline,
        }
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Record { statement, .. } => statement.as_str().as_bytes(),
            Self::Memory { content, .. } => content.as_bytes(),
        }
    }
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Record { key, version, .. } => write!(f, "Record({key:?}, {version}, ..)"),
            Self::Memory {
                source,
                key,
                revision,
                ..
            } => write!(f, "Memory({source:?}, {key:?}, {revision:?}, ..)"),
        }
    }
}

const OFF: GapKind = GapKind::Unavailable(Reason::SwitchedOff);

const DROPPED: GapKind = GapKind::Unavailable(Reason::Dropped);

const REASONS: [&str; 5] = ["absent", "switched-off", "unavailable", "dropped", "ended"];

const CLASSES: [&str; 3] = ["durable", "reference-only", "transient"];

impl GapKind {
    fn words(self) -> String {
        match self {
            Self::Unavailable(reason) => format!("unavailable {}", REASONS[reason as usize]),
            Self::Withheld(class) => format!("withheld {}", CLASSES[class as usize]),
            kind => format!("{kind:?}").to_lowercase(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatherQuery {
    text: Query,
    limit: PageLimit,
    deadline_ms: u64,
    sources: Vec<SourceName>,
    session: Option<SessionName>,
    subject: Option<SubjectId>,
}

impl GatherQuery {
    /// `new` returns `Some` when `Query::new` accepts `text`, `PageLimit::new` accepts `limit`, `deadline_ms`
    /// lies in `1..=LEASE_TERM_MS / 3`, and `sources` is nonempty or `subject` is `Some`, with each name once,
    /// distinct from `tod` and free of whitespace and control characters.
    #[must_use]
    pub fn new(
        text: &str,
        limit: usize,
        deadline_ms: u64,
        sources: Vec<SourceName>,
        session: Option<SessionName>,
        subject: Option<SubjectId>,
    ) -> Option<Self> {
        let mut names = BTreeSet::from([SourceName::tod()]);
        let fits =
            |name: &SourceName| !name.as_str().contains(spaced) && names.insert(name.clone());
        let named = (!sources.is_empty() || subject.is_some()) && sources.iter().all(fits);
        let timed = (1..=LEASE_TERM_MS / 3).contains(&deadline_ms);
        let (text, limit) = (Query::new(text).ok()?, PageLimit::new(limit)?);
        (named && timed).then_some(Self {
            text,
            limit,
            deadline_ms,
            sources,
            session,
            subject,
        })
    }
}

const fn spaced(c: char) -> bool {
    c.is_whitespace() || c.is_control()
}

#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gathered {
    Whole {
        items: Vec<Item>,
        more: bool,
    },
    Partial {
        items: Vec<Item>,
        more: bool,
        gaps: BTreeSet<Gap>,
    },
}

impl Gathered {
    pub fn whole(&self) -> Result<&[Item], &BTreeSet<Gap>> {
        match self {
            Self::Whole { items, .. } => Ok(items),
            Self::Partial { gaps, .. } => Err(gaps),
        }
    }
}

pub struct Retriever {
    provider: Option<Arc<dyn Retrieval>>,
    list: BTreeMap<SourceName, Retention>,
    generation: AtomicU64,
}

#[derive(Default)]
struct Out {
    gaps: BTreeSet<Gap>,
    items: Vec<Item>,
    more: bool,
    bound: Option<Identity>,
    binding: Option<Binding>,
    hits: Vec<Hit>,
    tod: bool,
    generation: u64,
    walk_rows: Vec<(Key, Option<u64>)>,
}

enum Halt {
    Source(GapKind),
    Call(GapKind),
    Late,
}

impl Out {
    fn put<'a>(
        &mut self,
        sources: impl IntoIterator<Item = &'a SourceName>,
        kind: GapKind,
    ) -> Result<(), KernelError> {
        for source in sources.into_iter().cloned() {
            self.gaps.insert(Gap { source, kind });
        }
        Ok(())
    }
}

impl Retriever {
    #[must_use]
    pub fn new(
        provider: Option<Arc<dyn Retrieval>>,
        list: BTreeMap<SourceName, Retention>,
    ) -> Self {
        Self {
            provider,
            list,
            generation: AtomicU64::new(0),
        }
    }

    pub fn enable(&self) {
        self.generation.fetch_or(1, SeqCst);
    }

    pub fn disable(&self) {
        self.generation
            .update(SeqCst, SeqCst, |n| n.wrapping_add(n & 1));
    }

    pub fn gather(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        run: RunId,
        query: &GatherQuery,
    ) -> Result<Gathered, KernelError> {
        let (task, version) = kernel.running(lease)?;
        let id = run_entry_id(run, TraceLabel::Checkpoint, 0);
        let begun = kernel.run_entry(id, &task, run, TraceLabel::Checkpoint)?;
        begun.ok_or(KernelError::NotFound(Key::TraceEntry(id)))?;
        let mut out = Out::default();
        let kept = match query.subject {
            Some(subject) => {
                if self.provider.is_some()
                    && self.list.get(&SourceName::tod()) == Some(&Retention::Durable)
                    && self.generation.load(SeqCst) & 1 != 0
                {
                    out.walk_rows.push((Key::Task(task.id), Some(version)));
                    kernel.scope_chain(task.scope, &mut out.walk_rows)?;
                }
                candidates(kernel, task.id, subject, &mut out)?
            }
            None => Vec::new(),
        };
        let deadline = kernel.now()?.as_millis().checked_add(query.deadline_ms);
        let deadline = Timestamp::from_millis(deadline.ok_or(KernelError::OutOfRange)?);
        self.provider_part(kernel, (lease, run), deadline, query, &kept, &mut out)?;
        let mut items = self.reads(kernel, (lease, run), deadline, &mut out)?;
        let hits = std::mem::take(&mut out.hits);
        let ranked = hits.iter().enumerate().filter_map(|(at, hit)| match hit {
            Hit::Record(key, _) => kept.iter().find(|kept| kept.key == *key).map(|c| (at, c)),
            Hit::Memory(..) => None,
        });
        let limit = query.limit.get();
        let fallback = kept.iter().take(if out.tod { 0 } else { limit });
        for (at, candidate) in ranked.chain(fallback.map(|candidate| (usize::MAX, candidate))) {
            match reread(kernel, task.id, candidate)? {
                Ok(statement) => items.push((
                    at,
                    Item::Record {
                        key: candidate.key.clone(),
                        version: candidate.version,
                        statement,
                        deadline,
                    },
                )),
                Err(kind) => out.put([&SourceName::tod()], kind)?,
            }
        }
        out.more |= !out.tod && kept.len() > limit;
        items.sort_by_key(|(at, _)| *at);
        out.items = items.into_iter().map(|(_, item)| item).collect();
        kernel.running(lease)?;
        let (items, more, gaps) = (out.items, out.more, out.gaps);
        if gaps.is_empty() {
            return Ok(Gathered::Whole { items, more });
        }
        assert!(!gaps.is_empty(), "a partial result names a gap");
        let cost = Cost::from_billionths(0);
        let context = TraceContext::new(task.id, run, cost, task.scope, task.compartment);
        let kind = TraceKind::new("retrieval-gap").expect("a well-formed label");
        let payload = TracePayload::Bytes(payload(out.bound, &gaps));
        kernel.record_trace(&context, kind, payload)?;
        Ok(Gathered::Partial { items, more, gaps })
    }

    fn provider_part(
        &self,
        kernel: &Kernel,
        (lease, run): (&Lease, RunId),
        deadline: Timestamp,
        query: &GatherQuery,
        kept: &[Candidate],
        out: &mut Out,
    ) -> Result<(), KernelError> {
        let (tod, ask) = (SourceName::tod(), !kept.is_empty());
        let asked = query.sources.iter().chain(ask.then_some(&tod));
        let generation = self.generation.load(SeqCst);
        out.generation = generation;
        let enabled = || self.generation.load(SeqCst) == generation;
        let provider = match (&self.provider, generation & 1 != 0) {
            (None, _) => return out.put(asked, GapKind::Unavailable(Reason::Absent)),
            (Some(_), false) => return out.put(asked, GapKind::Unavailable(Reason::SwitchedOff)),
            (Some(provider), true) => provider,
        };
        let mut rows = Vec::new();
        let Some((identity, home)) = home_identity(kernel, lease.task, &mut rows)? else {
            return out.put(asked, GapKind::Denied);
        };
        let mut left = BTreeSet::new();
        for source in asked {
            let kind = match self.list.get(source) {
                _ if !home && *source != tod => GapKind::Denied,
                None => GapKind::Rejected,
                Some(Retention::Transient) => GapKind::Withheld(Retention::Transient),
                Some(&class) if *source == tod && class != Retention::Durable => {
                    GapKind::Withheld(class)
                }
                Some(Retention::Durable | Retention::ReferenceOnly) => {
                    left.insert(source.clone());
                    continue;
                }
            };
            out.put([source], kind)?;
        }
        if left.is_empty() {
            return Ok(());
        }
        kernel.running(lease)?;
        if !enabled() {
            return out.put(&left, GapKind::Unavailable(Reason::SwitchedOff));
        }
        let reach = left.clone();
        let sent = left.remove(&tod);
        let durable = left
            .iter()
            .any(|source| self.list[source] == Retention::Durable);
        let read = durable.then_some(Operation::Read);
        let Ok(id) = kernel.mint(CorrelationId::mint) else {
            return out.put(&reach, GapKind::Rejected);
        };
        let bind = BindRequest {
            call: Call { id, deadline },
            identity,
            sources: left,
            operations: [Operation::Find].into_iter().chain(read).collect(),
            session: query.session.clone(),
            versions: BTreeSet::from([VERSION]),
        };
        let judged = |rows: &mut Vec<(Key, Option<u64>)>| -> Result<Result<Timestamp, GapKind>, KernelError> {
            let (_, version) = kernel.running(lease)?;
            if !enabled() {
                return Ok(Err(GapKind::Unavailable(Reason::SwitchedOff)));
            }
            let now = kernel.now()?;
            let changed = rows[0].1 != Some(version) || !kernel.unchanged(&rows[1..])?;
            let again =
                |(i, at): (Identity, bool)| i == identity && (at || bind.sources.is_empty());
            if changed && !home_identity(kernel, lease.task, rows)?.is_some_and(again) {
                return Ok(Err(GapKind::Denied));
            }
            Ok(Ok(now))
        };
        let dropped = |_| GapKind::Unavailable(Reason::Dropped);
        let home = (!bind.sources.is_empty()).then_some(identity);
        ahead(kernel, (lease, run), ("retrieval-bind", id), home, &rows)?;
        if !enabled() {
            return out.put(&reach, OFF);
        }
        out.bound = Some(identity);
        let reply = provider.bind(&bind);
        let offer = match judged(&mut rows)?
            .and_then(|now| reply.accept(&bind.call, now).map_err(dropped))
        {
            Ok(BindAnswer::Bound(offer)) => offer,
            Ok(BindAnswer::Refused(refusal)) => {
                return out.put(&reach, refused(&refusal));
            }
            Err(kind) => return out.put(&reach, kind),
        };
        let Some(binding) = bind.take(offer) else {
            return out.put(&reach, DROPPED);
        };
        let granted = binding.sources();
        let after = || granted.iter().chain(sent.then_some(&tod));
        out.put(bind.sources.difference(granted), GapKind::Denied)?;
        if (granted.is_empty() && !sent) || !binding.operations().contains(&Operation::Find) {
            return out.put(after(), GapKind::Denied);
        }
        let Ok(id) = kernel.mint(CorrelationId::mint) else {
            return out.put(after(), GapKind::Rejected);
        };
        let versions = |c: &Candidate| (c.key.clone(), Expect::Version(c.version));
        let candidates = if !sent {
            Vec::new()
        } else if !out.walk_rows.is_empty()
            && kernel.unchanged(&out.walk_rows)?
            && kernel.hold(kept.iter().map(versions))?
        {
            kept.to_vec()
        } else {
            let mut candidates = Vec::new();
            for candidate in kept {
                match reread(kernel, lease.task, candidate)? {
                    Ok(text) => candidates.push(Candidate {
                        key: candidate.key.clone(),
                        version: candidate.version,
                        text,
                    }),
                    Err(kind) => out.put([&tod], kind)?,
                }
            }
            if candidates.is_empty() && granted.is_empty() {
                return Ok(());
            }
            if !kernel.unchanged(&rows)? || !kernel.hold(candidates.iter().map(versions))? {
                return Err(KernelError::Contended);
            }
            candidates
        };
        if sent {
            kernel.running(lease)?;
            if !enabled() {
                return out.put(after(), OFF);
            }
            if kernel.now()? > deadline {
                return out.put(after(), DROPPED);
            }
        }
        let mut held = rows.clone();
        held.extend(candidates.iter().map(|c| (c.key.clone(), Some(c.version))));
        ahead(kernel, (lease, run), ("retrieval-find", id), home, &held)?;
        if !enabled() {
            return out.put(after(), OFF);
        }
        if sent && kernel.now()? > deadline {
            return out.put(after(), DROPPED);
        }
        let find = FindRequest {
            call: Call { id, deadline },
            binding: binding.id().clone(),
            query: query.text.clone(),
            sources: granted.iter().cloned().collect(),
            candidates,
            limit: query.limit,
        };
        let reply = provider.find(&find);
        let kind = match judged(&mut rows)?
            .and_then(|now| reply.accept(&find.call, now, &binding).map_err(dropped))
        {
            Ok(FindAnswer::Found(found)) => return self.found(&find, found, binding, out),
            Ok(FindAnswer::Unavailable) => GapKind::Unavailable(Reason::Unavailable),
            Ok(FindAnswer::Ended) => GapKind::Unavailable(Reason::Ended),
            Ok(FindAnswer::Rejected) => GapKind::Rejected,
            Err(kind) => kind,
        };
        out.put(after(), kind)
    }

    fn found(
        &self,
        request: &FindRequest,
        found: Found,
        binding: Binding,
        out: &mut Out,
    ) -> Result<(), KernelError> {
        let (tod, mut seen) = (SourceName::tod(), BTreeSet::new());
        let sent = !request.candidates.is_empty();
        let reach = || request.sources.iter().chain(sent.then_some(&tod));
        let open = request.candidates.iter().map(|c| (&c.key, c.version));
        let mut open: BTreeSet<_> = open.collect();
        let kept = found.hits.len() <= request.limit.get()
            && found.hits.iter().all(|hit| match hit {
                Hit::Memory(source, key, _) => {
                    request.sources.contains(source) && seen.insert((source, key))
                }
                Hit::Record(key, version) => open.remove(&(key, *version)),
            });
        if !kept {
            return out.put(reach(), DROPPED);
        }
        for source in reach() {
            let (_, lack) = covered(found.covers.get(source));
            if let Some(kind) = lack {
                out.put([source], kind)?;
            }
        }
        let usable = |source: &SourceName| covered(found.covers.get(source)).0;
        let read = binding.operations().contains(&Operation::Read);
        for hit in found.hits.iter().cloned() {
            match &hit {
                Hit::Memory(source, ..) if usable(source) => match self.list[source] {
                    Retention::Durable if !read => out.put([source], GapKind::Denied)?,
                    Retention::Durable => out.hits.push(hit),
                    class => out.put([source], GapKind::Withheld(class))?,
                },
                Hit::Record(..) if usable(&tod) => out.hits.push(hit),
                Hit::Memory(..) | Hit::Record(..) => {}
            }
        }
        (out.more, out.tod, out.binding) = (found.more, sent && usable(&tod), Some(binding));
        Ok(())
    }

    fn reads(
        &self,
        kernel: &Kernel,
        asker: (&Lease, RunId),
        deadline: Timestamp,
        out: &mut Out,
    ) -> Result<Vec<(usize, Item)>, KernelError> {
        let (mut items, mut denied, mut late, mut gave) =
            (Vec::new(), BTreeSet::new(), false, false);
        let Some(binding) = out.binding.take() else {
            return Ok(items);
        };
        let (generation, mut rows) = (out.generation, Vec::new());
        for (at, hit) in out.hits.clone().into_iter().enumerate() {
            let Hit::Memory(source, key, expected) = hit else {
                continue;
            };
            if denied.contains(&source) {
                continue;
            }
            if late {
                out.put([&source], DROPPED)?;
                continue;
            }
            let Ok(id) = kernel.mint(CorrelationId::mint) else {
                out.put([&source], GapKind::Rejected)?;
                continue;
            };
            let request = ReadRequest {
                call: Call { id, deadline },
                binding: binding.id().clone(),
                source: source.clone(),
                key,
                expected,
            };
            let kind = match self.read(kernel, asker, &binding, request, generation, &mut rows)? {
                Ok(item) => {
                    gave = true;
                    items.push((at, item));
                    continue;
                }
                Err(Halt::Source(kind)) => kind,
                Err(Halt::Late) => {
                    late = true;
                    DROPPED
                }
                Err(Halt::Call(kind)) => {
                    if kind != GapKind::Unavailable(Reason::Ended) {
                        items.clear();
                    }
                    out.put(binding.sources(), kind)?;
                    break;
                }
            };
            if kind == GapKind::Denied {
                out.gaps.retain(|gap| gap.source != source);
                items.retain(
                    |(_, it)| !matches!(it, Item::Memory { source: s, .. } if *s == source),
                );
                denied.insert(source.clone());
            }
            out.put([&source], kind)?;
        }
        let at_home = Some((binding.identity(), true));
        if gave && home_identity(kernel, asker.0.task, &mut rows)? != at_home {
            items.clear();
            out.put(binding.sources(), GapKind::Denied)?;
        }
        Ok(items)
    }

    fn read(
        &self,
        kernel: &Kernel,
        (lease, run): (&Lease, RunId),
        binding: &Binding,
        mut request: ReadRequest,
        generation: u64,
        rows: &mut Vec<(Key, Option<u64>)>,
    ) -> Result<Result<Item, Halt>, KernelError> {
        let provider = self.provider.as_ref().ok_or(KernelError::Unavailable)?;
        for refresh in [false, true] {
            kernel.running(lease)?;
            if self.generation.load(SeqCst) != generation {
                return Ok(Err(Halt::Call(OFF)));
            }
            if home_identity(kernel, lease.task, rows)? != Some((binding.identity(), true)) {
                return Ok(Err(Halt::Call(GapKind::Denied)));
            }
            if refresh {
                let Ok(id) = kernel.mint(CorrelationId::mint) else {
                    return Ok(Err(Halt::Source(GapKind::Rejected)));
                };
                request.call.id = id;
            }
            let asked = ("retrieval-read", request.call.id);
            let home = Some(binding.identity());
            ahead(kernel, (lease, run), asked, home, rows)?;
            if self.generation.load(SeqCst) != generation {
                return Ok(Err(Halt::Call(OFF)));
            }
            let reply = provider.read(&request);
            kernel.running(lease)?;
            if self.generation.load(SeqCst) != generation {
                return Ok(Err(Halt::Call(OFF)));
            }
            let now = kernel.now()?;
            let kind = match reply.accept(&request.call, now, binding) {
                Err(_) if now > request.call.deadline => return Ok(Err(Halt::Late)),
                Err(_) => DROPPED,
                Ok(ReadAnswer::Content(served)) if served.revision != request.expected => DROPPED,
                Ok(ReadAnswer::Content(served))
                    if matches!(served.freshness, Freshness::Behind(_)) =>
                {
                    GapKind::Stale
                }
                Ok(ReadAnswer::Content(served)) => {
                    expose(kernel, lease)?;
                    return Ok(Ok(Item::Memory {
                        source: request.source,
                        key: request.key,
                        revision: served.revision,
                        provenance: served.provenance,
                        content: served.content,
                        deadline: request.call.deadline,
                    }));
                }
                Ok(ReadAnswer::Changed(revision)) if !refresh => {
                    request.expected = revision;
                    continue;
                }
                Ok(ReadAnswer::Changed(_)) => GapKind::Stale,
                Ok(ReadAnswer::Missing) => GapKind::Missing,
                Ok(ReadAnswer::Denied) => GapKind::Denied,
                Ok(ReadAnswer::Unavailable) => GapKind::Unavailable(Reason::Unavailable),
                Ok(ReadAnswer::Ended) => {
                    return Ok(Err(Halt::Call(GapKind::Unavailable(Reason::Ended))));
                }
                Ok(ReadAnswer::Rejected) => GapKind::Rejected,
            };
            return Ok(Err(Halt::Source(kind)));
        }
        unreachable!("the refresh returns")
    }
}

/// `ahead` commits the entry of `request` with the fence of `lease`. It then returns `Contended` if a row behind the
/// first in `rows` moved, if `held.scope` differs from the scope of the second row, or if `held.compartment` differs
/// from the compartment of the workspace in `home`.
fn ahead(
    kernel: &Kernel,
    (lease, run): (&Lease, RunId),
    request: Asked,
    home: Option<Identity>,
    rows: &[(Key, Option<u64>)],
) -> Result<(), KernelError> {
    let (task, _) = kernel.running(lease)?;
    let entry = asked(&task, run, request, kernel.now()?);
    kernel.record_asked(Some(lease), &[], entry)?;
    let stands = kernel.unchanged(&rows[1..])?;
    let (held, _) = kernel.running(lease)?;
    let leaf = Key::Scope(held.scope);
    let at = |it: Identity| held.compartment == CompartmentId::of(it.workspace().scope());
    let stays = stands && rows.get(1).is_some_and(|row| row.0 == leaf) && home.is_none_or(at);
    stays.then_some(()).ok_or(KernelError::Contended)
}

fn candidates(
    kernel: &Kernel,
    task: TaskId,
    subject: SubjectId,
    out: &mut Out,
) -> Result<Vec<Candidate>, KernelError> {
    let entry = IndexEntry::ResultOf(subject);
    let keys = kernel.holding_as(&entry, |(claim, _): (Claim, u64)| Key::Claim(claim.id))?;
    let mut kept = Vec::new();
    for key in keys {
        let verified = |(claim, _): &(Claim, u64)| {
            claim.subject == subject && claim.state == ClaimState::Verified
        };
        let Some((claim, version)) = served(kernel, task, &key)?.filter(verified) else {
            continue;
        };
        if kept.len() == PageLimit::MAX.get() {
            return out.put([&SourceName::tod()], GapKind::Part).map(|()| kept);
        }
        let text = claim.statement;
        kept.push(Candidate { key, version, text });
    }
    Ok(kept)
}

fn served(kernel: &Kernel, task: TaskId, key: &Key) -> Result<Option<(Claim, u64)>, KernelError> {
    kernel.attempt(|| {
        let claim = match kernel.read(task, key) {
            Ok(Record::Claim(claim)) => claim,
            Err(KernelError::Denied(DenialKind::Read)) => return Ok(Plan::Done(None)),
            Ok(_) => return Err(KernelError::Unavailable),
            Err(error) => return Err(error),
        };
        Ok(match kernel.load::<Claim>(key)? {
            Some((row, version)) if row == claim => Plan::Done(Some((claim, version))),
            _ => Plan::Retry,
        })
    })
}

fn reread(
    kernel: &Kernel,
    task: TaskId,
    candidate: &Candidate,
) -> Result<Result<Statement, GapKind>, KernelError> {
    Ok(match served(kernel, task, &candidate.key)? {
        None => Err(GapKind::Denied),
        Some((claim, version)) if version == candidate.version => Ok(claim.statement),
        Some(_) => Err(GapKind::Stale),
    })
}

fn expose(kernel: &Kernel, lease: &Lease) -> Result<(), KernelError> {
    let put = kernel.attempt(|| {
        let (mut task, version) = kernel.running(lease)?;
        if task.exposed {
            return Ok(Plan::Done(()));
        }
        task.exposed = true;
        let put = Transaction::new().fence(lease.task, lease.token);
        let put = put.put(Record::Task(task), Expect::Version(version));
        Ok(Plan::Commit(put, ()))
    });
    match put {
        Err(KernelError::LeaseLost | KernelError::Contended) if kernel.cancelled(lease.task) => {
            Err(KernelError::TaskCancelled)
        }
        other => other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvidenceTurn {
    Model(ModelOutcome),
    Expired,
}

pub fn evidence_turn(
    kernel: &Kernel,
    lease: &Lease,
    run: RunId,
    policy: &ModelPolicy,
    own: &[u8],
    evidence: &[Item],
    limit: Cost,
) -> Result<EvidenceTurn, KernelError> {
    let now = kernel.now()?;
    if evidence.iter().any(|item| now > item.deadline()) {
        return Ok(EvidenceTurn::Expired);
    }
    let parts = evidence.iter().map(Item::bytes);
    let append = [own].into_iter().chain(parts).collect::<Vec<_>>().concat();
    let outcome = kernel.model_call(lease, run, policy, &append, limit)?;
    Ok(EvidenceTurn::Model(outcome))
}
const fn covered(cover: Option<&Cover>) -> (bool, Option<GapKind>) {
    use Freshness::{Behind, Current, Unstated};
    match cover {
        Some(Cover::Whole(Behind(_)) | Cover::Part(Behind(_))) => (false, Some(GapKind::Stale)),
        Some(Cover::Whole(Current(_) | Unstated)) => (true, None),
        Some(Cover::Part(Current(_) | Unstated)) => (true, Some(GapKind::Part)),
        Some(Cover::Denied) => (false, Some(GapKind::Denied)),
        None | Some(Cover::Unavailable) => (false, Some(GapKind::Unavailable(Reason::Unavailable))),
    }
}

const fn refused(refusal: &Refusal) -> GapKind {
    match refusal {
        Refusal::Version(_) | Refusal::Unavailable => GapKind::Unavailable(Reason::Unavailable),
        Refusal::Scope => GapKind::Denied,
        Refusal::Session | Refusal::Rejected => GapKind::Rejected,
    }
}

fn home_identity(
    kernel: &Kernel,
    task: TaskId,
    rows: &mut Vec<(Key, Option<u64>)>,
) -> Result<Option<(Identity, bool)>, KernelError> {
    let identity = match kernel.identity(task) {
        Ok(identity) => identity,
        Err(KernelError::Denied(DenialKind::Read)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let home = CompartmentId::of(identity.workspace().scope());
    kernel.attempt(|| {
        let key = Key::Task(task);
        let (row, version) = kernel.fetch::<Task>(key.clone())?;
        rows.clear();
        rows.push((key, Some(version)));
        let chain = kernel.scope_chain(row.scope, rows)?;
        if !kernel.unchanged(rows)? {
            return Ok(Plan::Retry);
        }
        let scopes = chain.iter().flatten().map(|(scope, _)| scope);
        let same = row.is_well_formed() && Identity::of_chain(scopes) == Some(identity);
        let reads = chain.is_some_and(|chain| chain_reads(&chain, home));
        let at = row.compartment == home && reads;
        Ok(Plan::Done(same.then_some((identity, at))))
    })
}

fn payload(bound: Option<Identity>, gaps: &BTreeSet<Gap>) -> Vec<u8> {
    let mut text = String::from("retrieval-gap 1\n");
    if let Some(identity) = bound {
        let (workspace, principal) = (identity.workspace().scope(), identity.principal().scope());
        let _ = writeln!(text, "bind {workspace} {principal}");
    }
    for gap in gaps {
        let _ = writeln!(text, "{} {}", gap.source.as_str(), gap.kind.words());
    }
    text.into_bytes()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use tod_core::ports::retrieval::{Cover, Freshness, SourceName, View};

    use super::{Gap, GapKind, Reason, Retention, covered, payload};

    const fn word(kind: GapKind) -> &'static str {
        match kind {
            GapKind::Part => "part",
            GapKind::Stale => "stale",
            GapKind::Missing => "missing",
            GapKind::Denied => "denied",
            GapKind::Unavailable(Reason::Absent) => "unavailable absent",
            GapKind::Unavailable(Reason::SwitchedOff) => "unavailable switched-off",
            GapKind::Unavailable(Reason::Unavailable) => "unavailable unavailable",
            GapKind::Unavailable(Reason::Dropped) => "unavailable dropped",
            GapKind::Unavailable(Reason::Ended) => "unavailable ended",
            GapKind::Rejected => "rejected",
            GapKind::Withheld(Retention::Durable) => "withheld durable",
            GapKind::Withheld(Retention::ReferenceOnly) => "withheld reference-only",
            GapKind::Withheld(Retention::Transient) => "withheld transient",
        }
    }

    #[test]
    fn each_kind_reason_and_class_has_the_word_of_the_total_match() {
        let reasons = [
            Reason::Absent,
            Reason::SwitchedOff,
            Reason::Unavailable,
            Reason::Dropped,
            Reason::Ended,
        ];
        let classes = [
            Retention::Durable,
            Retention::ReferenceOnly,
            Retention::Transient,
        ];
        let mut kinds = vec![
            GapKind::Part,
            GapKind::Stale,
            GapKind::Missing,
            GapKind::Denied,
            GapKind::Rejected,
        ];
        kinds.extend(reasons.map(GapKind::Unavailable));
        kinds.extend(classes.map(GapKind::Withheld));
        for kind in kinds {
            assert_eq!(kind.words(), word(kind), "{kind:?}");
        }
    }

    #[test]
    fn each_cover_decides_whether_its_keys_are_used_and_which_gap_it_leaves() {
        let view = || View::new("v0").unwrap();
        let rows = [
            (Some(Cover::Whole(Freshness::Unstated)), true, None),
            (Some(Cover::Whole(Freshness::Current(view()))), true, None),
            (
                Some(Cover::Part(Freshness::Unstated)),
                true,
                Some(GapKind::Part),
            ),
            (
                Some(Cover::Part(Freshness::Current(view()))),
                true,
                Some(GapKind::Part),
            ),
            (
                Some(Cover::Whole(Freshness::Behind(view()))),
                false,
                Some(GapKind::Stale),
            ),
            (
                Some(Cover::Part(Freshness::Behind(view()))),
                false,
                Some(GapKind::Stale),
            ),
            (Some(Cover::Denied), false, Some(GapKind::Denied)),
            (
                Some(Cover::Unavailable),
                false,
                Some(GapKind::Unavailable(Reason::Unavailable)),
            ),
            (None, false, Some(GapKind::Unavailable(Reason::Unavailable))),
        ];
        for (cover, used, lack) in rows {
            assert_eq!(covered(cover.as_ref()), (used, lack), "{cover:?}");
        }
    }

    #[test]
    fn the_payload_writes_each_kind_reason_and_class_word_in_the_order_of_the_set() {
        let reasons = [
            Reason::Ended,
            Reason::Absent,
            Reason::Dropped,
            Reason::SwitchedOff,
            Reason::Unavailable,
        ];
        let mut kinds = vec![
            GapKind::Withheld(Retention::Transient),
            GapKind::Rejected,
            GapKind::Withheld(Retention::ReferenceOnly),
            GapKind::Denied,
            GapKind::Missing,
            GapKind::Stale,
            GapKind::Part,
        ];
        kinds.extend(reasons.map(GapKind::Unavailable));
        let source = SourceName::new("memo").unwrap();
        let gaps: BTreeSet<Gap> = kinds
            .into_iter()
            .map(|kind| Gap {
                source: source.clone(),
                kind,
            })
            .collect();
        let words = [
            "part",
            "stale",
            "missing",
            "denied",
            "unavailable absent",
            "unavailable switched-off",
            "unavailable unavailable",
            "unavailable dropped",
            "unavailable ended",
            "rejected",
            "withheld reference-only",
            "withheld transient",
        ];
        let lines: String = words
            .iter()
            .map(|words| format!("memo {words}\n"))
            .collect();
        let text = String::from_utf8(payload(None, &gaps)).unwrap();
        assert_eq!(text, format!("retrieval-gap 1\n{lines}"));
    }
}
