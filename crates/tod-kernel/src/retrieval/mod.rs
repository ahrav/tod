//! This module consumes the retrieval port.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tod_core::identity::Identity;
use tod_core::ports::record_store::{Expect, IndexEntry, PageLimit, Record, Transaction};
use tod_core::ports::retrieval::{
    BindAnswer, BindRequest, Binding, Call, Candidate, Content, Cover, Dropped, FindAnswer,
    FindRequest, Found, Freshness, Hit, MemoryKey, Operation, Provenance, Query, ReadAnswer,
    ReadRequest, Refusal, Retrieval, Revision, SessionName, SourceName, VERSION,
};
use tod_core::records::{
    Claim, ClaimState, CompartmentId, CorrelationId, Cost, Key, RunId, Statement, SubjectId, Task,
    TaskId, Timestamp, TraceKind,
};
use tod_core::trace::{TraceContext, TraceLabel, TracePayload, run_entry_id};
use tod_core::verbs::{LEASE_TERM_MS, Lease, ModelOutcome, ModelPolicy};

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
    on: AtomicBool,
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
        let gaps = sources
            .into_iter()
            .cloned()
            .map(|source| Gap { source, kind });
        self.gaps.extend(gaps);
        Ok(())
    }
}

impl Retriever {
    #[must_use]
    pub fn new(
        provider: Option<Arc<dyn Retrieval>>,
        list: BTreeMap<SourceName, Retention>,
    ) -> Self {
        let on = AtomicBool::new(false);
        Self { provider, list, on }
    }

    pub fn enable(&self) {
        self.on.store(true, Ordering::SeqCst);
    }

    pub fn disable(&self) {
        self.on.store(false, Ordering::SeqCst);
    }

    fn on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    pub fn gather(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        run: RunId,
        query: &GatherQuery,
    ) -> Result<Gathered, KernelError> {
        let (task, _) = kernel.running(lease)?;
        let id = run_entry_id(run, TraceLabel::Checkpoint, 0);
        let begun = kernel.run_entry(id, &task, run, TraceLabel::Checkpoint)?;
        begun.ok_or(KernelError::NotFound(Key::TraceEntry(id)))?;
        let mut out = Out::default();
        let kept = match query.subject {
            Some(subject) => candidates(kernel, task.id, subject, &mut out)?,
            None => Vec::new(),
        };
        let deadline = kernel.now()?.as_millis().checked_add(query.deadline_ms);
        let deadline = Timestamp::from_millis(deadline.ok_or(KernelError::OutOfRange)?);
        self.provider_part(kernel, lease, deadline, query, &kept, &mut out)?;
        let mut items = self.reads(kernel, lease, deadline, &mut out)?;
        let hits = std::mem::take(&mut out.hits);
        let ranked = hits.iter().enumerate().filter_map(|(at, hit)| match hit {
            Hit::Record(key, _) => kept.iter().find(|kept| kept.key == *key).map(|c| (at, c)),
            Hit::Memory(..) => None,
        });
        let limit = query.limit.get();
        let fallback = kept.iter().take(if out.tod { 0 } else { limit });
        for (at, candidate) in ranked.chain(fallback.map(|candidate| (usize::MAX, candidate))) {
            match reread(kernel, task.id, candidate, deadline)? {
                Ok(item) => items.push((at, item)),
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
        let cost = Cost::from_billionths(0);
        let context = TraceContext::new(task.id, run, cost, task.scope, task.compartment);
        let kind = TraceKind::new("retrieval-gap").expect("a well-formed label");
        kernel.record_trace(
            &context,
            kind,
            TracePayload::Bytes(payload(out.bound, &gaps)),
        )?;
        assert!(!gaps.is_empty(), "a partial result names a gap");
        Ok(Gathered::Partial { items, more, gaps })
    }

    fn provider_part(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        deadline: Timestamp,
        query: &GatherQuery,
        kept: &[Candidate],
        out: &mut Out,
    ) -> Result<(), KernelError> {
        let tod = SourceName::tod();
        let asked = query
            .sources
            .iter()
            .chain((!kept.is_empty()).then_some(&tod));
        let asked = &asked.cloned().collect::<BTreeSet<_>>();
        let provider = match (&self.provider, self.on()) {
            (None, _) => return out.put(asked, GapKind::Unavailable(Reason::Absent)),
            (Some(_), false) => return out.put(asked, GapKind::Unavailable(Reason::SwitchedOff)),
            (Some(provider), true) => provider,
        };
        let Some(identity) = home_identity(kernel, lease.task)? else {
            return out.put(asked, GapKind::Denied);
        };
        let mut left = BTreeSet::new();
        for source in asked {
            let kind = match self.list.get(source) {
                None => GapKind::Rejected,
                Some(Retention::Transient) => GapKind::Withheld(Retention::Transient),
                Some(&class) if *source == tod && class != Retention::Durable => {
                    GapKind::Withheld(class)
                }
                Some(_) => {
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
        if !self.on() {
            return out.put(&left, GapKind::Unavailable(Reason::SwitchedOff));
        }
        let sent = left.remove(&tod);
        let durable = left
            .iter()
            .any(|source| self.list[source] == Retention::Durable);
        let read = durable.then_some(Operation::Read);
        let Ok(id) = kernel.mint(CorrelationId::mint) else {
            return out.put(&left, GapKind::Rejected);
        };
        let request = BindRequest {
            call: Call { id, deadline },
            identity,
            sources: left,
            operations: [Operation::Find].into_iter().chain(read).collect(),
            session: query.session.clone(),
            versions: BTreeSet::from([VERSION]),
        };
        out.bound = Some(identity);
        let reach = request.sources.iter().chain(sent.then_some(&tod));
        let reach = reach.cloned().collect::<BTreeSet<_>>();
        let reply = provider.bind(&request);
        let accept = |now| reply.accept(&request.call, now);
        let offer = match self.judged(kernel, lease, accept)? {
            Ok(BindAnswer::Bound(offer)) => offer,
            Ok(BindAnswer::Refused(refusal)) => {
                return out.put(&reach, refused(&refusal));
            }
            Err(reason) => return out.put(&reach, GapKind::Unavailable(reason)),
        };
        let Some(binding) = request.take(offer) else {
            return out.put(&reach, GapKind::Unavailable(Reason::Dropped));
        };
        let granted = binding.sources();
        out.put(request.sources.difference(granted), GapKind::Denied)?;
        if granted.is_empty() && !sent {
            return Ok(());
        }
        let Ok(id) = kernel.mint(CorrelationId::mint) else {
            return out.put(granted, GapKind::Rejected);
        };
        let request = FindRequest {
            call: Call { id, deadline },
            binding: binding.id().clone(),
            query: query.text.clone(),
            sources: granted.iter().cloned().collect(),
            candidates: kept.iter().filter(|_| sent).cloned().collect(),
            limit: query.limit,
        };
        let reply = provider.find(&request);
        let accept = |now| reply.accept(&request.call, now, &binding);
        let kind = match self.judged(kernel, lease, accept)? {
            Ok(FindAnswer::Found(found)) => return self.found(&request, found, binding, out),
            Ok(FindAnswer::Unavailable) => GapKind::Unavailable(Reason::Unavailable),
            Ok(FindAnswer::Ended) => GapKind::Unavailable(Reason::Ended),
            Ok(FindAnswer::Rejected) => GapKind::Rejected,
            Err(reason) => GapKind::Unavailable(reason),
        };
        out.put(reached(&request, &tod), kind)
    }

    fn judged<T>(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        accept: impl FnOnce(Timestamp) -> Result<T, Dropped>,
    ) -> Result<Result<T, Reason>, KernelError> {
        let now = kernel.now()?;
        kernel.running(lease)?;
        if !self.on() {
            return Ok(Err(Reason::SwitchedOff));
        }
        Ok(accept(now).map_err(|_| Reason::Dropped))
    }

    fn found(
        &self,
        request: &FindRequest,
        found: Found,
        binding: Binding,
        out: &mut Out,
    ) -> Result<(), KernelError> {
        let (tod, mut seen) = (SourceName::tod(), BTreeSet::new());
        let mut open: BTreeSet<_> = request
            .candidates
            .iter()
            .map(|c| (&c.key, c.version))
            .collect();
        let kept = found.hits.len() <= request.limit.get()
            && found.hits.iter().all(|hit| match hit {
                Hit::Memory(source, key, _) => {
                    request.sources.contains(source) && seen.insert((source, key))
                }
                Hit::Record(key, version) => open.remove(&(key, *version)),
            });
        if !kept {
            return out.put(
                reached(request, &tod),
                GapKind::Unavailable(Reason::Dropped),
            );
        }
        let mut usable = BTreeSet::new();
        for source in reached(request, &tod) {
            let (used, lack) = covered(found.covers.get(source));
            if used {
                usable.insert(source);
            }
            if let Some(kind) = lack {
                out.put([source], kind)?;
            }
        }
        for hit in found.hits {
            match &hit {
                Hit::Memory(source, ..) if usable.contains(source) => match self.list[source] {
                    Retention::Durable => out.hits.push(hit),
                    class => out.put([source], GapKind::Withheld(class))?,
                },
                Hit::Record(..) if usable.contains(&tod) => out.hits.push(hit),
                Hit::Memory(..) | Hit::Record(..) => {}
            }
        }
        (out.more, out.tod, out.binding) = (found.more, usable.contains(&tod), Some(binding));
        Ok(())
    }

    fn reads(
        &self,
        kernel: &Kernel,
        lease: &Lease,
        deadline: Timestamp,
        out: &mut Out,
    ) -> Result<Vec<(usize, Item)>, KernelError> {
        let (mut items, mut denied, mut late) = (Vec::new(), BTreeSet::new(), false);
        let (Some(provider), Some(binding)) = (&self.provider, out.binding.take()) else {
            return Ok(items);
        };
        for (at, hit) in out.hits.clone().into_iter().enumerate() {
            let Hit::Memory(source, key, expected) = hit else {
                continue;
            };
            if denied.contains(&source) || late {
                out.put([&source].into_iter().filter(|_| late), DROPPED)?;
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
            let kind = match self.read(provider.as_ref(), kernel, lease, &binding, request)? {
                Ok(item) => {
                    items.push((at, item));
                    continue;
                }
                Err(Halt::Source(kind)) => kind,
                Err(Halt::Late) => {
                    late = true;
                    DROPPED
                }
                Err(Halt::Call(kind)) => {
                    items.retain(|_| kind == GapKind::Unavailable(Reason::Ended));
                    out.put(binding.sources(), kind)?;
                    break;
                }
            };
            if kind == GapKind::Denied {
                items.retain(
                    |(_, item)| !matches!(item, Item::Memory { source: of, .. } if *of == source),
                );
                denied.insert(source.clone());
            }
            out.put([&source], kind)?;
        }
        if !items.is_empty() && home_identity(kernel, lease.task)? != Some(binding.identity()) {
            items.clear();
            out.put(binding.sources(), GapKind::Denied)?;
        }
        Ok(items)
    }

    fn read(
        &self,
        provider: &dyn Retrieval,
        kernel: &Kernel,
        lease: &Lease,
        binding: &Binding,
        mut request: ReadRequest,
    ) -> Result<Result<Item, Halt>, KernelError> {
        for refresh in [false, true] {
            kernel.running(lease)?;
            if !self.on() {
                return Ok(Err(Halt::Call(OFF)));
            }
            if home_identity(kernel, lease.task)? != Some(binding.identity()) {
                return Ok(Err(Halt::Call(GapKind::Denied)));
            }
            if refresh {
                let Ok(id) = kernel.mint(CorrelationId::mint) else {
                    return Ok(Err(Halt::Source(GapKind::Rejected)));
                };
                request.call.id = id;
            }
            let (reply, mut late) = (provider.read(&request), false);
            let accept = |now| {
                let answer = reply.accept(&request.call, now, binding);
                answer.inspect_err(|dropped| late = *dropped == Dropped::Late)
            };
            let kind = match self.judged(kernel, lease, accept)? {
                Err(Reason::SwitchedOff) => return Ok(Err(Halt::Call(OFF))),
                Err(_) if late => return Ok(Err(Halt::Late)),
                Err(reason) => GapKind::Unavailable(reason),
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

fn reached<'a>(
    request: &'a FindRequest,
    tod: &'a SourceName,
) -> impl Iterator<Item = &'a SourceName> {
    let sent = !request.candidates.is_empty();
    request.sources.iter().chain(sent.then_some(tod))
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
        let Some((claim, version)) = served(kernel, task, &key)? else {
            continue;
        };
        if claim.state != ClaimState::Verified {
            continue;
        }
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
    deadline: Timestamp,
) -> Result<Result<Item, GapKind>, KernelError> {
    Ok(match served(kernel, task, &candidate.key)? {
        None => Err(GapKind::Denied),
        Some((claim, version))
            if version == candidate.version && claim.state == ClaimState::Verified =>
        {
            Ok(Item::Record {
                key: candidate.key.clone(),
                version,
                statement: claim.statement,
                deadline,
            })
        }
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
    let mut append = own.to_vec();
    evidence
        .iter()
        .for_each(|item| append.extend_from_slice(item.bytes()));
    kernel
        .model_call(lease, run, policy, &append, limit)
        .map(EvidenceTurn::Model)
}

const fn covered(cover: Option<&Cover>) -> (bool, Option<GapKind>) {
    match cover {
        Some(Cover::Whole(Freshness::Behind(_)) | Cover::Part(Freshness::Behind(_))) => {
            (false, Some(GapKind::Stale))
        }
        Some(Cover::Whole(_)) => (true, None),
        Some(Cover::Part(_)) => (true, Some(GapKind::Part)),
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

fn home_identity(kernel: &Kernel, task: TaskId) -> Result<Option<Identity>, KernelError> {
    let identity = match kernel.identity(task) {
        Ok(identity) => identity,
        Err(KernelError::Denied(DenialKind::Read)) => return Ok(None),
        Err(error) => return Err(error),
    };
    let home = CompartmentId::of(identity.workspace().scope());
    kernel.attempt(|| {
        let key = Key::Task(task);
        let (row, version) = kernel.fetch::<Task>(key.clone())?;
        let mut rows = vec![(key, Some(version))];
        let chain = kernel.scope_chain(row.scope, &mut rows)?;
        if !kernel.unchanged(&rows)? {
            return Ok(Plan::Retry);
        }
        let reads = chain.is_some_and(|chain| chain_reads(&chain, home));
        Ok(Plan::Done(
            (row.compartment == home && reads).then_some(identity),
        ))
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

    use tod_core::ports::retrieval::SourceName;

    use super::{Gap, GapKind, Reason, Retention, payload};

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
